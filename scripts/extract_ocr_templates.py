#!/usr/bin/env python3
"""Extract crisp zero-NN bitmask templates from real 640x360 Wukong frames."""
from PIL import Image
import os

W, H = 640, 360

def find_e_cap(im):
    px = im.load()
    best = None
    for y in range(130, 300):
        for x in range(120, 560):
            r, g, b = px[x, y]
            if r < 165 or g < 165 or b < 160 or abs(r - b) > 25:
                continue
            w_cnt = sum(1 for dy in range(8) for dx in range(8) if min(px[x + dx, y + dy]) > 160)
            if w_cnt < 32:
                continue
            rd = sum(1 for dy in range(8) for dx in range(10, 20) if sum(px[x + dx, y + dy]) < 240)
            ld = sum(1 for dy in range(8) for dx in range(-4, -1) if sum(px[x + dx, y + dy]) < 240)
            if rd < 45 or ld < 12:
                continue
            e_dark = sum(1 for dy in range(2, 6) for dx in range(2, 6) if sum(px[x + dx, y + dy]) < 360)
            score = w_cnt + rd + e_dark * 5
            if best is None or score > best[0]:
                best = (score, x, y)
    return best

def extract_word_grid(paths, x_off=12, y_off=0, gw=48, gh=8):
    acc = [[0.0] * gw for _ in range(gh)]
    n = 0
    for p in paths:
        if not os.path.exists(p):
            continue
        im = Image.open(p).convert("RGB")
        b = find_e_cap(im)
        if not b:
            print(f"WARN: no [E] found in {p}")
            continue
        _, x, y = b
        px = im.load()
        for dy in range(gh):
            for dx in range(gw):
                r, g, b_ = px[x + x_off + dx, y + y_off + dy]
                lum = (r + g + b_) / 3.0
                acc[dy][dx] += 1.0 if lum > 140.0 else (-1.0 if lum < 90.0 else 0.0)
        n += 1
        print(f"  used {p} @ ({x},{y})")
    return [[round(acc[dy][dx] * 10.0 / max(1, n)) for dx in range(gw)] for dy in range(gh)]

print("Extracting OFFER_INCENSE (48x8):")
offer = extract_word_grid([
    "/tmp/ep251_prompt1.png",
    "/tmp/human_p1.png",
    "/tmp/human_p2.png",
    "/tmp/human_p4.png",
])
for row in offer:
    print("  [" + ",".join(f"{v:3d}" for v in row) + "],")

print("\nExtracting GATHER (48x8):")
gather = extract_word_grid([
    "/tmp/ep258_prompt1.png",
    "/tmp/ep254_prompt1.png",
    "/tmp/human_p3.png",
])
for row in gather:
    print("  [" + ",".join(f"{v:3d}" for v in row) + "],")

print("\nExtracting E_KEYCAP (8x8):")
e_cap = extract_word_grid([
    "/tmp/ep251_prompt1.png",
    "/tmp/ep258_prompt1.png",
    "/tmp/ep254_prompt1.png",
    "/tmp/human_p1.png",
], x_off=0, y_off=0, gw=8, gh=8)
for row in e_cap:
    print("  [" + ",".join(f"{v:3d}" for v in row) + "],")
