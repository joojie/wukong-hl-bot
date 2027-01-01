#!/usr/bin/env python3
"""Automated gameplay trace reviewer & frozen live benchmark scorecard (stdlib only).

Reads one or more `--trace` CSV files (`t_ms,hp,stamina,focus,boss_hp,threat,flow,
dot_x,prompt,map,mt,td,tl,act`), computes live benchmark KPIs, and emits ranked
causal heuristic hypotheses backed by exact tick/timestamp evidence.
"""
import csv
import os
import sys
from collections import Counter
from typing import Dict, List, Tuple


def review_file(path: str) -> Dict[str, object]:
    with open(path, newline="", encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    if not rows:
        return {"path": path, "rows": 0}

    n = len(rows)
    t_end = max(1, int(rows[-1]["t_ms"]))
    dur_s = t_end / 1000.0
    fps = n / dur_s

    acts = Counter(r["act"] for r in rows)
    nonzero_flow = sum(1 for r in rows if float(r["flow"]) > 0.05)
    map_ticks = sum(1 for r in rows if r["map"] == "1")
    prompt_ticks = sum(1 for r in rows if r["prompt"] == "1")
    nav_ticks = acts["Sprint"] + acts["Fwd"]
    esc_ticks = acts["Left"] + acts["Right"] + acts["Jump"] + acts["Back"] + acts["Sweep"]

    # Detect sustained deaths (hp > 0.15 -> hp <= 0.01 outside map for >= 5 consecutive ticks)
    deaths: List[int] = []
    was_alive = False
    zero_streak = 0
    for i, r in enumerate(rows):
        hp = float(r["hp"])
        if r["map"] == "1":
            zero_streak = 0
            continue
        if hp > 0.15:
            was_alive = True
            zero_streak = 0
        elif was_alive and hp <= 0.01:
            zero_streak += 1
            if zero_streak == 15:
                # Ignore HUD fade-outs caused by opening Journeyer's Chart or ShrineMenu.
                look = rows[i:min(n, i + 45)]
                if not any(w["map"] == "1" or w["act"] == "Map" for w in look):
                    deaths.append(i)
                was_alive = False

    # Early/wasted dodges (Dodge while threat < 0.15)
    early_dodges = [
        i for i, r in enumerate(rows)
        if r["act"] == "Dodge" and float(r["threat"]) < 0.15
    ]

    # Missed low-HP heals (hp in (0.03, 0.35), engaged, dropping without Heal nearby)
    missed_heals: List[Tuple[int, float]] = []
    last_miss = -120
    for i, r in enumerate(rows):
        hp = float(r["hp"])
        bhp = float(r["boss_hp"])
        if 0.03 < hp < 0.35 and bhp > 0.05 and r["map"] == "0" and i - last_miss >= 120:
            win = rows[max(0, i - 30):min(n, i + 30)]
            if not any(w["act"] in ("Heal", "Cloud", "Immob") for w in win):
                missed_heals.append((i, hp))
                last_miss = i

    # Sustained wall stalls (flow < 0.06 for >= 1500 ms outside map and combat)
    stalls: List[Tuple[int, int, int]] = []
    stall_start = None
    for i, r in enumerate(rows):
        t = int(r["t_ms"])
        calm = r["map"] == "0" and float(r["boss_hp"]) <= 0.05 and float(r["threat"]) <= 0.25
        if calm and float(r["flow"]) < 0.06:
            if stall_start is None:
                stall_start = (i, t)
        else:
            if stall_start is not None:
                dur = t - stall_start[1]
                if dur >= 1500:
                    stalls.append((stall_start[0], i, dur))
                stall_start = None
    if stall_start is not None:
        dur = t_end - stall_start[1]
        if dur >= 1500:
            stalls.append((stall_start[0], n - 1, dur))

    # Build ranked causal hypotheses
    hyps: List[Tuple[int, str, str]] = []
    if deaths:
        hyps.append((
            100,
            "Survival / Death Recovery",
            f"{len(deaths)} sustained death drop(s) detected (ticks {deaths[:5]}). Inspect low-HP heal timing / dodge safety margin.",
        ))
    if missed_heals:
        hyps.append((
            85,
            "Increase Healing Safety Threshold",
            f"{len(missed_heals)} engaged low-HP window(s) without Heal/Cloud/Immob (first tick={missed_heals[0][0]}, hp={missed_heals[0][1]:.2f}).",
        ))
    if stalls:
        worst = max(stalls, key=lambda x: x[2])
        tot_stall_s = sum(x[2] for x in stalls) / 1000.0
        hyps.append((
            70 + min(25, int(tot_stall_s / 5)),
            "Reduce Wall / Scan Idle Stalls",
            f"{len(stalls)} calm low-flow stall(s) totaling {tot_stall_s:.1f}s (worst: ticks {worst[0]}..{worst[1]}, {worst[2]/1000:.1f}s).",
        ))
    if len(early_dodges) >= 5 and acts["Dodge"] > 0 and len(early_dodges) * 2 >= acts["Dodge"]:
        hyps.append((
            50,
            "Raise Dodge Threat Confidence Gate",
            f"{len(early_dodges)}/{acts['Dodge']} dodges fired at threat<0.15 (sample ticks {early_dodges[:5]}).",
        ))
    if acts["Idle"] * 100 >= n * 92 and nav_ticks < n * 0.03:
        hyps.append((
            45,
            "Boost Forward Cruise Duty Cycle",
            f"Idle={acts['Idle']}/{n} ({acts['Idle']*100/n:.1f}%) while Sprint+Fwd={nav_ticks} ({nav_ticks*100/n:.2f}%).",
        ))
    hyps.sort(key=lambda x: -x[0])

    deaths_per_hr = len(deaths) * (3600.0 / dur_s)
    print(f"=== Frozen Live Trace Review: {os.path.basename(path)} ===")
    print(f"  duration      : {dur_s:.1f}s ({n} ticks @ {fps:.1f} FPS)")
    print(f"  deaths        : {len(deaths)} ({deaths_per_hr:.1f}/hr)")
    print(f"  active_flow   : {nonzero_flow}/{n} ({nonzero_flow*100/n:.1f}%)")
    print(f"  nav vs escape : Sprint+Fwd={nav_ticks} | Escape={esc_ticks} | MapTicks={map_ticks} | PromptTicks={prompt_ticks}")
    print(
        f"  combat        : Light={acts['Light']} Heavy={acts['Heavy']} Dodge={acts['Dodge']} "
        f"Heal={acts['Heal']} Immob={acts['Immob']} Cloud={acts['Cloud']} Lock={acts['Lock']}"
    )
    print(f"  early_dodges  : {len(early_dodges)} | missed_low_hp_heals={len(missed_heals)} | calm_stalls={len(stalls)}")
    if hyps:
        print("  Ranked Heuristic Hypotheses:")
        for rank, (prio, title, evidence) in enumerate(hyps, 1):
            print(f"    {rank}. [prio={prio}] {title}: {evidence}")
    else:
        print("  Ranked Heuristic Hypotheses: none — clean run!")

    return {
        "path": path,
        "rows": n,
        "dur_s": dur_s,
        "deaths": len(deaths),
        "active_pct": nonzero_flow * 100.0 / n,
        "stalls": len(stalls),
    }


def main() -> int:
    paths = sys.argv[1:]
    if not paths:
        print("Usage: review_trace.py <trace1.csv> [trace2.csv ...]", file=sys.stderr)
        return 2
    for p in paths:
        if not os.path.exists(p):
            print(f"Missing trace: {p}", file=sys.stderr)
            return 2
        review_file(p)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
