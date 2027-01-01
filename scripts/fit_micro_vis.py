#!/usr/bin/env python3
"""
Cranmer-style Zero-NN Micro Visual Categorizer Trainer (100% Python stdlib, zero NumPy).

Implements:
  1. Lighting-invariant 16x16 patch normalization: X_norm = (X - mean) / (std + eps)
  2. Curvature-weighted feature maps: S = X_norm * [dxx, dyy, dxy] (Cranmer's X * grad(grad(X)))
  3. Low-frequency 2D DCT cosine projection (M x M modes per curvature channel) + optional 2x2 color-opponent means
  4. Closed-form ridge regression: W = solve(F^T F + lambda*I, F^T Y) via Gauss-Jordan (zero NN, zero backprop)
  5. i8 quantization + ready-to-paste zero-dependency Rust const weight table.

Usage:
  python3 scripts/fit_micro_vis.py --self-test --emit-rust
  python3 scripts/fit_micro_vis.py --data ./dataset --modes 3 --emit-rust
"""

from __future__ import annotations

import argparse
import glob
import math
import os
import random
import sys
from typing import List, Tuple

N = 16


def load_ppm_p6(path: str) -> Tuple[int, int, bytes]:
    """Zero-dependency P6 PPM loader -> (w, h, raw_rgb_bytes)."""
    with open(path, "rb") as f:
        magic = f.readline().strip()
        if magic != b"P6":
            raise ValueError(f"{path}: expected P6 PPM, got {magic!r}")
        tokens: List[bytes] = []
        while len(tokens) < 3:
            line = f.readline()
            if not line:
                raise ValueError(f"{path}: truncated PPM header")
            line = line.split(b"#", 1)[0].strip()
            if line:
                tokens.extend(line.split())
        w, h, maxv = int(tokens[0]), int(tokens[1]), int(tokens[2])
        if maxv != 255:
            raise ValueError(f"{path}: unsupported maxval {maxv}")
        raw = f.read(w * h * 3)
        return w, h, raw


def load_image(path: str) -> Tuple[int, int, bytes]:
    if path.lower().endswith(".ppm"):
        return load_ppm_p6(path)
    try:
        from PIL import Image  # optional for PNG/JPG
    except ImportError as exc:
        raise RuntimeError(f"Install pillow to read {path}, or convert to P6 .ppm") from exc
    im = Image.open(path).convert("RGB")
    return im.width, im.height, im.tobytes()


def downsample_16x16(w: int, h: int, raw: bytes) -> Tuple[List[List[float]], List[List[float]], List[List[float]]]:
    """Area-average downsample RGB bytes -> 16x16 (R, G, B) grids in [0, 1]."""
    rr = [[0.0] * N for _ in range(N)]
    gg = [[0.0] * N for _ in range(N)]
    bb = [[0.0] * N for _ in range(N)]
    for j in range(N):
        y0 = (j * h) // N
        y1 = max(y0 + 1, ((j + 1) * h) // N)
        for i in range(N):
            x0 = (i * w) // N
            x1 = max(x0 + 1, ((i + 1) * w) // N)
            sr = sg = sb = cnt = 0
            for y in range(y0, y1):
                row_off = y * w * 3
                for x in range(x0, x1):
                    idx = row_off + x * 3
                    sr += raw[idx]
                    sg += raw[idx + 1]
                    sb += raw[idx + 2]
                    cnt += 1
            inv = 1.0 / (255.0 * cnt)
            rr[j][i] = sr * inv
            gg[j][i] = sg * inv
            bb[j][i] = sb * inv
    return rr, gg, bb


def dct_basis(modes: int) -> List[List[float]]:
    """Precompute (modes, 16) 1D DCT-II cosine table (matches pure-Rust static table)."""
    c: List[List[float]] = []
    for u in range(modes):
        scale = math.sqrt(1.0 / N) if u == 0 else math.sqrt(2.0 / N)
        c.append([scale * math.cos(math.pi * u * (x + 0.5) / N) for x in range(N)])
    return c


def dct2d(s: List[List[float]], basis: List[List[float]]) -> List[float]:
    m = len(basis)
    # T = basis @ S -> (m, N)
    tmp = [
        [sum(basis[u][y] * s[y][x] for y in range(N)) for x in range(N)]
        for u in range(m)
    ]
    # out = T @ basis^T -> (m, m) flattened
    out: List[float] = []
    for u in range(m):
        for v in range(m):
            out.append(sum(tmp[u][x] * basis[v][x] for x in range(N)))
    return out


def extract_features(w: int, h: int, raw: bytes, modes: int = 3, use_color: bool = True) -> List[float]:
    """Cranmer-style X * grad(grad(X)) -> 2D DCT low-frequency spectral vector."""
    rr, gg, bb = downsample_16x16(w, h, raw)
    luma = [[0.299 * rr[y][x] + 0.587 * gg[y][x] + 0.114 * bb[y][x] for x in range(N)] for y in range(N)]
    mean = sum(luma[y][x] for y in range(N) for x in range(N)) / (N * N)
    var = sum((luma[y][x] - mean) ** 2 for y in range(N) for x in range(N)) / (N * N)
    inv_std = 1.0 / (math.sqrt(var) + 1e-4)
    xg = [[(luma[y][x] - mean) * inv_std for x in range(N)] for y in range(N)]

    def at(y: int, x: int) -> float:
        return xg[max(0, min(N - 1, y))][max(0, min(N - 1, x))]

    s_xx = [[0.0] * N for _ in range(N)]
    s_yy = [[0.0] * N for _ in range(N)]
    s_xy = [[0.0] * N for _ in range(N)]
    for y in range(N):
        for x in range(N):
            v = xg[y][x]
            s_xx[y][x] = v * (at(y, x + 1) - 2.0 * v + at(y, x - 1))
            s_yy[y][x] = v * (at(y + 1, x) - 2.0 * v + at(y - 1, x))
            s_xy[y][x] = v * 0.25 * (at(y + 1, x + 1) - at(y + 1, x - 1) - at(y - 1, x + 1) + at(y - 1, x - 1))

    basis = dct_basis(modes)
    feats: List[float] = []
    for s in (s_xx, s_yy, s_xy):
        feats.extend(dct2d(s, basis))

    if use_color:
        for ch_a, ch_b in ((rr, gg), (bb, rr)):
            for qy in (0, 8):
                for qx in (0, 8):
                    q_mean = sum(ch_a[y][x] - ch_b[y][x] for y in range(qy, qy + 8) for x in range(qx, qx + 8)) / 64.0
                    feats.append(q_mean)

    feats.append(1.0)  # constant bias term
    return feats


def solve_linear_multi(A: List[List[float]], B: List[List[float]]) -> List[List[float]]:
    """Solve A X = B for X (k x c) via Gauss-Jordan with partial pivoting."""
    k = len(A)
    c = len(B[0])
    M = [A[i][:] + B[i][:] for i in range(k)]
    for col in range(k):
        piv = max(range(col, k), key=lambda r: abs(M[r][col]))
        M[col], M[piv] = M[piv], M[col]
        diag = M[col][col]
        if abs(diag) < 1e-12:
            diag = 1e-12
        inv_d = 1.0 / diag
        row_c = M[col]
        for j in range(col, k + c):
            row_c[j] *= inv_d
        for r in range(k):
            if r == col:
                continue
            f = M[r][col]
            if f == 0.0:
                continue
            row_r = M[r]
            for j in range(col, k + c):
                row_r[j] -= f * row_c[j]
    return [M[i][k:] for i in range(k)]


def fit_ridge(F: List[List[float]], y: List[int], n_classes: int, lam: float = 0.1) -> List[List[float]]:
    """Closed-form multi-class ridge regression -> W of shape (C, K)."""
    k = len(F[0])
    A = [[0.0] * k for _ in range(k)]
    B = [[0.0] * n_classes for _ in range(k)]
    for row, cls in zip(F, y):
        for i in range(k):
            ri = row[i]
            ai = A[i]
            for j in range(i, k):
                ai[j] += ri * row[j]
            bi = B[i]
            for c in range(n_classes):
                bi[c] += ri * (1.0 if c == cls else -1.0)
    for i in range(k):
        for j in range(i):
            A[i][j] = A[j][i]
        A[i][i] += lam if i < k - 1 else lam * 0.01
    X = solve_linear_multi(A, B)  # (K, C)
    return [[X[i][c] for i in range(k)] for c in range(n_classes)]


def quantize_i8(W: List[List[float]]) -> Tuple[List[List[int]], List[float]]:
    W_i8: List[List[int]] = []
    scales: List[float] = []
    for row in W:
        m = max(max(abs(v) for v in row), 1e-6)
        scales.append(m)
        W_i8.append([max(-127, min(127, int(round(v / m * 127.0)))) for v in row])
    return W_i8, scales


def predict_float(f: List[float], W: List[List[float]]) -> int:
    best_c, best_s = 0, -1e30
    for c, row in enumerate(W):
        s = sum(a * b for a, b in zip(row, f))
        if s > best_s:
            best_s, best_c = s, c
    return best_c


def predict_i8(f: List[float], W_i8: List[List[int]], scales: List[float]) -> int:
    best_c, best_s = 0, -1e30
    for c, (row, sc) in enumerate(zip(W_i8, scales)):
        s = sum(a * b for a, b in zip(row, f)) * sc
        if s > best_s:
            best_s, best_c = s, c
    return best_c


def kfold_eval(F: List[List[float]], y: List[int], n_classes: int, lam: float, folds: int = 5) -> Tuple[float, float]:
    rng = random.Random(42)
    idx = list(range(len(y)))
    rng.shuffle(idx)
    f_ok = q_ok = 0
    for fold in range(folds):
        val = [idx[i] for i in range(len(idx)) if i % folds == fold]
        trn = [idx[i] for i in range(len(idx)) if i % folds != fold]
        W = fit_ridge([F[i] for i in trn], [y[i] for i in trn], n_classes, lam)
        W_i8, scales = quantize_i8(W)
        for i in val:
            if predict_float(F[i], W) == y[i]:
                f_ok += 1
            if predict_i8(F[i], W_i8, scales) == y[i]:
                q_ok += 1
    return f_ok / len(y), q_ok / len(y)


def emit_rust(classes: List[str], W_i8: List[List[int]], scales: List[float], modes: int, use_color: bool) -> str:
    c_n, k_n = len(W_i8), len(W_i8[0])
    cls_str = ", ".join(f'"{c}"' for c in classes)
    lines = [
        "// Auto-generated by scripts/fit_micro_vis.py (zero-NN Cranmer spectral ridge classifier)",
        f"pub const MICRO_CLASSES: [&str; {c_n}] = [{cls_str}];",
        f"pub const MICRO_MODES: usize = {modes};",
        f"pub const MICRO_COLOR: bool = {'true' if use_color else 'false'};",
        f"pub const MICRO_FEATS: usize = {k_n};",
        f"// Total quantized weight bytes: {c_n * k_n} B",
        f"pub const MICRO_W: [[i8; {k_n}]; {c_n}] = [",
    ]
    for row in W_i8:
        lines.append("    [" + ", ".join(str(v) for v in row) + "],")
    lines.append("];")
    lines.append(
        f"pub const MICRO_SCALE: [f32; {c_n}] = ["
        + ", ".join(f"{s:.6}" for s in scales)
        + "];"
    )
    return "\n".join(lines)


def run_self_test(modes: int, use_color: bool, lam: float, show_rust: bool) -> int:
    """Synthetic 4-class Wukong ROI stress test: false_slat, e_gather, e_shrine, loot_dot."""
    rng = random.Random(7)
    classes = ["false_slat", "e_gather", "e_shrine", "loot_dot"]
    F: List[List[float]] = []
    y: List[int] = []

    for cls_idx in range(4):
        for _ in range(40):
            bg = rng.randint(35, 175)
            g0, g1 = rng.uniform(-30, 30), rng.uniform(-30, 30)
            dx, dy = rng.randint(-2, 2), rng.randint(-2, 2)
            buf = bytearray(24 * 24 * 3)
            for py in range(24):
                for px in range(24):
                    grad = g0 + (g1 - g0) * (px / 23.0)
                    r = g = b = bg + grad + rng.gauss(0, 14)
                    if cls_idx == 0:
                        if 10 + dx <= px <= 11 + dx:
                            r += 95; g += 95; b += 95
                    elif cls_idx == 1:
                        if 6 + dy <= py < 18 + dy and 4 + dx <= px < 14 + dx:
                            r *= 0.25; g *= 0.25; b *= 0.25
                        if 8 + dy <= py < 16 + dy and 6 + dx <= px < 12 + dx:
                            r = g = b = 240
                        if 10 + dy <= py < 14 + dy and 15 + dx <= px < 20 + dx:
                            r = g = b = 220
                    elif cls_idx == 2:
                        if 6 + dy <= py < 18 + dy and 2 + dx <= px < 11 + dx:
                            r *= 0.25; g *= 0.25; b *= 0.25
                        if 8 + dy <= py < 16 + dy and 4 + dx <= px < 9 + dx:
                            r = g = b = 240
                        if 9 + dy <= py < 15 + dy and 11 + dx <= px < 22 + dx:
                            r, g, b = 245, 220, 165
                    else:
                        r2 = (py - (12 + dy)) ** 2 + (px - (12 + dx)) ** 2
                        if r2 <= 18:
                            r *= 0.45; g *= 0.45; b *= 0.45
                        if r2 <= 6:
                            r, g, b = 250, 240, 200
                    idx = (py * 24 + px) * 3
                    buf[idx] = max(0, min(255, int(r)))
                    buf[idx + 1] = max(0, min(255, int(g)))
                    buf[idx + 2] = max(0, min(255, int(b)))
            F.append(extract_features(24, 24, bytes(buf), modes=modes, use_color=use_color))
            y.append(cls_idx)

    f_acc, q_acc = kfold_eval(F, y, len(classes), lam)
    W = fit_ridge(F, y, len(classes), lam)
    W_i8, scales = quantize_i8(W)
    print(
        f"self-test (4 classes x 40 patches, K={len(F[0])}, weights={len(classes)*len(F[0])} B): "
        f"5-fold float_acc={f_acc*100:.1f}% | i8_quant_acc={q_acc*100:.1f}%"
    )
    if show_rust:
        print("\n" + emit_rust(classes, W_i8, scales, modes, use_color))
    return 0 if q_acc >= 0.95 else 1


def main() -> int:
    ap = argparse.ArgumentParser(description="Fit Cranmer-style zero-NN micro visual categorizer (stdlib only).")
    ap.add_argument("--self-test", action="store_true", help="Run synthetic 4-class Wukong ROI self-test")
    ap.add_argument("--data", type=str, help="Directory with one subfolder per class containing .ppm/.png files")
    ap.add_argument("--modes", type=int, default=3, help="2D DCT modes per curvature channel (default: 3)")
    ap.add_argument("--no-color", action="store_true", help="Disable 2x2 color-opponent features")
    ap.add_argument("--lam", type=float, default=0.1, help="Ridge regularization lambda (default: 0.1)")
    ap.add_argument("--emit-rust", action="store_true", help="Print Rust const weight table")
    args = ap.parse_args()

    use_color = not args.no_color
    if args.self_test:
        return run_self_test(args.modes, use_color, args.lam, args.emit_rust)

    if not args.data:
        ap.print_help()
        return 2

    classes = sorted(d for d in os.listdir(args.data) if os.path.isdir(os.path.join(args.data, d)))
    if len(classes) < 2:
        print("Need at least 2 class subdirectories under --data", file=sys.stderr)
        return 2

    F: List[List[float]] = []
    y: List[int] = []
    for idx, cname in enumerate(classes):
        paths = sorted(
            glob.glob(os.path.join(args.data, cname, "*.ppm"))
            + glob.glob(os.path.join(args.data, cname, "*.png"))
            + glob.glob(os.path.join(args.data, cname, "*.jpg"))
        )
        for p in paths:
            w, h, raw = load_image(p)
            F.append(extract_features(w, h, raw, modes=args.modes, use_color=use_color))
            y.append(idx)
        print(f"  class[{idx}] {cname}: {len(paths)} images")

    f_acc, q_acc = kfold_eval(F, y, len(classes), args.lam, folds=min(5, len(y)))
    W = fit_ridge(F, y, len(classes), args.lam)
    W_i8, scales = quantize_i8(W)
    print(
        f"dataset ({len(classes)} classes, N={len(y)}, K={len(F[0])}, weights={len(classes)*len(F[0])} B): "
        f"cv_float_acc={f_acc*100:.1f}% | cv_i8_quant_acc={q_acc*100:.1f}%"
    )
    if args.emit_rust:
        print("\n" + emit_rust(classes, W_i8, scales, args.modes, use_color))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
