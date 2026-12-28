#!/usr/bin/env python3
"""Train the quantum shogi NNUE from raw self-play rows.

Rows come from `haitaka_cli json datagen` (quantum feature build): 128 bytes
each, see haitaka/src/extended/quantum/nnue.rs. Features are computed here in
torch and must match `nnue::features` exactly; `--check FEATURES_JSONL`
compares them with `haitaka_cli json features` output.

Export format QNN1 (float32) is read by `QNnue::from_bytes`, which quantizes
it on load; `haitaka_cli json quantize --nnue x.qnn --out x.qnq` writes the
quantized QNQ1 file (half the size) that is shipped. `--intref X.qnq` with
`--check FEATURES_JSONL` evaluates the QNQ1 file with a bit-exact integer
reference and compares it with the Rust evaluation in the JSONL.
"""
import argparse
import json
import math
import struct
import time

import numpy as np
import torch
import torch.nn as nn

BOARD_KIND = 0
BOARD_POP = BOARD_KIND + 2 * 2 * 2 * 8 * 81
HAND_ANY = BOARD_POP + 2 * 2 * 5 * 81
HAND_DET = HAND_ANY + 2 * 2 * 8 * 20
KING_CAND = HAND_DET + 2 * 2 * 8 * 20
FEATURES = KING_CAND + 2 * 9
# Training-only factorizer rows, folded into the real rows on export:
# board kind without square, popcount bucket without square, and a per hand
# group weight linear in the count.
V_KIND = FEATURES
V_POP = V_KIND + 64
V_HAND = V_POP + 20
TRAIN_ROWS = V_HAND + 64
PAD = TRAIN_ROWS
SCALE = 600.0
RESULT_UNKNOWN = 127

ROW = np.dtype([
    ("pieces", np.uint8, (40, 3)),
    ("side", np.uint8),
    ("rule", np.uint8),
    ("score", "<i2"),
    ("result", np.int8),
    ("pad", np.uint8),
    ("ply", "<u2"),
])
assert ROW.itemsize == 128

WORLD = torch.arange(40) // 20  # (40,)
POP_BUCKET = torch.tensor([0, 0, 1, 2, 3, 3, 4, 4, 4])


def features(pieces, persp, factorize=False):
    """pieces: (B, 40, 3) uint8 tensor; persp: (B,) long. Returns (B, 426) long
    indices, or with `factorize` (indices, weights) including the virtual rows."""
    B = pieces.shape[0]
    sq = pieces[..., 0].long()
    flags = pieces[..., 1].long()
    mask = pieces[..., 2].long()
    present = (flags & 0x80) != 0
    on_board = present & (sq != 255)
    in_hand = present & (sq == 255)
    p = persp.view(B, 1)
    own = (flags & 1) ^ p
    wr = WORLD.view(1, 40) ^ p
    prom = (flags >> 1) & 1
    sqr = torch.where(p == 0, sq, 80 - sq).clamp(0, 80)
    k = torch.arange(8).view(1, 1, 8)
    bits = ((mask.unsqueeze(-1) >> k) & 1) != 0  # (B,40,8)
    g = own * 2 + wr  # (B,40)
    kind = BOARD_KIND + ((((g * 2 + prom) * 8).unsqueeze(-1) + k) * 81 + sqr.unsqueeze(-1))
    kind = torch.where(bits & on_board.unsqueeze(-1), kind, PAD).view(B, 320)
    pop = POP_BUCKET[torch.stack([((mask >> i) & 1) for i in range(8)], -1).sum(-1)]
    popf = torch.where(on_board, BOARD_POP + ((g * 5 + pop) * 81 + sqr), PAD)
    onehot = torch.nn.functional.one_hot(g, 4).float()  # (B,40,4)
    any_c = torch.einsum("bsg,bsk->bgk", onehot, (bits & in_hand.unsqueeze(-1)).float()).round().long()
    det = bits & in_hand.unsqueeze(-1) & (bits.sum(-1, keepdim=True) == 1)
    det_c = torch.einsum("bsg,bsk->bgk", onehot, det.float()).round().long()
    grp = (torch.arange(4).view(1, 4, 1) * 8 + k.view(1, 1, 8))  # (1,4,8)
    anyf = torch.where(any_c > 0, HAND_ANY + grp * 20 + any_c.clamp(max=20) - 1, PAD).view(B, 32)
    detf = torch.where(det_c > 0, HAND_DET + grp * 20 + det_c.clamp(max=20) - 1, PAD).view(B, 32)
    is_cand = present & ((mask & 0x80) != 0)
    cand = torch.stack([(is_cand & (wr == w)).sum(-1) for w in range(2)], -1)  # (B,2)
    candf = KING_CAND + torch.arange(2).view(1, 2) * 9 + cand.clamp(max=8)
    real = torch.cat([kind, popf, anyf, detf, candf], 1)
    if not factorize:
        return real
    vkind = torch.where(bits & on_board.unsqueeze(-1), V_KIND + (((g * 2 + prom) * 8).unsqueeze(-1) + k), PAD).view(B, 320)
    vpop = torch.where(on_board, V_POP + g * 5 + pop, PAD)
    hgrp = grp.expand(B, 4, 8)
    vany = torch.where(any_c > 0, V_HAND + hgrp, PAD).view(B, 32)
    vdet = torch.where(det_c > 0, V_HAND + 32 + hgrp, PAD).view(B, 32)
    idx = torch.cat([real, vkind, vpop, vany, vdet], 1)
    w = torch.ones(idx.shape, dtype=torch.float32)
    n = real.shape[1] + 320 + 40
    w[:, n:n + 32] = any_c.view(B, 32).float()
    w[:, n + 32:] = det_c.view(B, 32).float()
    return idx, w


def coalesce(weight):
    """Fold the factorizer rows into the real FEATURES rows."""
    real = weight[:FEATURES].clone()
    l1 = weight.shape[1]
    kind = real[BOARD_KIND:BOARD_POP].view(64, 81, l1)
    kind += weight[V_KIND:V_KIND + 64].view(64, 1, l1)
    pop = real[BOARD_POP:HAND_ANY].view(20, 81, l1)
    pop += weight[V_POP:V_POP + 20].view(20, 1, l1)
    c = torch.arange(1, 21, dtype=weight.dtype).view(1, 20, 1)
    for base, v in ((HAND_ANY, V_HAND), (HAND_DET, V_HAND + 32)):
        h = real[base:base + 640].view(32, 20, l1)
        h += c * weight[v:v + 32].view(32, 1, l1)
    return real


class Net(nn.Module):
    def __init__(self, l1, l2, l3):
        super().__init__()
        self.ft = nn.EmbeddingBag(PAD + 1, l1, mode="sum", padding_idx=PAD)
        self.ft_b = nn.Parameter(torch.full((l1,), 0.5))
        nn.init.normal_(self.ft.weight, 0, 0.02)
        with torch.no_grad():
            self.ft.weight[PAD].zero_()
        self.h1 = nn.Linear(2 * l1, l2)
        self.h2 = nn.Linear(l2, l3)
        self.out = nn.Linear(l3, 1)

    def forward(self, us, them, us_w=None, them_w=None):
        a = torch.clamp(self.ft(us, per_sample_weights=us_w) + self.ft_b, 0, 1)
        b = torch.clamp(self.ft(them, per_sample_weights=them_w) + self.ft_b, 0, 1)
        x = torch.cat([a, b], 1)
        x = torch.clamp(self.h1(x), 0, 1)
        x = torch.clamp(self.h2(x), 0, 1)
        return self.out(x).squeeze(1) * SCALE


def export(model, path, residual=False):
    l1 = model.ft_b.shape[0]
    l2, l3 = model.h1.out_features, model.h2.out_features
    parts = [
        coalesce(model.ft.weight.detach()),
        model.ft_b,
        model.h1.weight, model.h1.bias,
        model.h2.weight, model.h2.bias,
        model.out.weight.view(-1), model.out.bias,
    ]
    with open(path, "wb") as f:
        f.write((b"QNR1" if residual else b"QNN1") + struct.pack("<4If", FEATURES, l1, l2, l3, SCALE))
        for t in parts:
            f.write(t.detach().cpu().float().contiguous().numpy().astype("<f4").tobytes())


ROW_HC = np.dtype(ROW.descr + [("hc", "<i2")])


def load_rows(paths, residual=False, rules=(108,)):
    """Rows of the given rule ids, with the handcrafted evaluation from
    `<path>.hc` (written by `haitaka_cli json annotate`) when `residual`; zero
    otherwise. Early data also holds the handicap and pawn-fixed variants,
    which are separate rules."""
    parts = []
    for p in paths:
        raw = np.fromfile(p, dtype=ROW)
        rows = np.zeros(len(raw), dtype=ROW_HC)
        for name in ROW.names:
            rows[name] = raw[name]
        if residual:
            hc = np.fromfile(p + ".hc", dtype="<i2")
            assert len(hc) == len(raw), f"{p}.hc does not match {p}"
            rows["hc"] = hc
        parts.append(rows[np.isin(rows["rule"], rules)])
    return np.concatenate(parts)


def batch_tensors(rows):
    """((us, them, us_w, them_w), score, result) with factorized features."""
    pieces = torch.from_numpy(rows["pieces"].copy())
    side = torch.from_numpy(rows["side"].astype(np.int64))
    us, us_w = features(pieces, side, True)
    them, them_w = features(pieces, side ^ 1, True)
    score = torch.from_numpy(rows["score"].astype(np.float32))
    result = torch.from_numpy(rows["result"].astype(np.float32))
    hc = torch.from_numpy(rows["hc"].astype(np.float32))
    return (us, them, us_w, them_w), score, result, hc


def target_of(score, result, lam, clip):
    t = score.clamp(-clip, clip)
    if lam < 1.0:
        known = result != RESULT_UNKNOWN
        # Result in score units via the inverse of a 600-cp logistic at ~90%.
        r = result.clamp(-1, 1) * 1300.0
        t = torch.where(known, lam * t + (1 - lam) * r, t)
    return t


def huber(pred, target, clip):
    e = (pred - target) / clip
    a = e.abs()
    return torch.where(a <= 0.1, 0.5 * e * e, 0.1 * (a - 0.05)).mean()


def check(args):
    rows = load_rows([args.data[0]], args.residual, args.rules)
    lines = [json.loads(l) for l in open(args.check)]
    n = len(lines)
    pieces = torch.from_numpy(rows[:n]["pieces"].copy())
    side = torch.from_numpy(rows[:n]["side"].astype(np.int64))
    us, them = features(pieces, side), features(pieces, side ^ 1)
    bad = 0
    for i, line in enumerate(lines):
        for name, t in (("us", us[i]), ("them", them[i])):
            got = sorted(int(x) for x in t if int(x) != PAD)
            if got != line[name]:
                bad += 1
                if bad < 5:
                    print("mismatch row", i, name, sorted(set(got) ^ set(line[name])))
    print(f"checked {n} rows, {bad} mismatching halves")
    if args.init and lines[0].get("nnue") is not None:
        model = Net(args.l1, args.l2, args.l3)
        model.load_state_dict(torch.load(args.init))
        (inp, _, _, hc) = batch_tensors(rows[:n])
        with torch.no_grad():
            pred = model(*inp) + hc
        diffs = [abs(float(pred[i]) - line["nnue"]) for i, line in enumerate(lines)]
        # Rust evaluates the quantized network; the difference is rounding.
        print(f"|torch - rust| eval: mean {sum(diffs) / len(diffs):.2f} max {max(diffs):.1f}")


def read_qnq1(path):
    data = open(path, "rb").read()
    assert data[:4] == b"QNQ1", "not a QNQ1 network"
    flags, feats, l1, l2, l3 = struct.unpack_from("<5I", data, 4)
    (scale,) = struct.unpack_from("<f", data, 24)
    shifts = list(data[28:32])
    assert feats == FEATURES
    off = 32

    def take(dtype, count):
        nonlocal off
        arr = np.frombuffer(data, dtype=dtype, count=count, offset=off)
        off += arr.nbytes
        return arr.astype(np.int64)

    pad = lambda n: (n + 31) // 32 * 32
    net = {"residual": bool(flags & 1), "scale": scale, "shifts": shifts, "l1": l1}
    net["ft_b"] = take("<i2", l1)
    net["ft_w"] = take("<i2", feats * l1).reshape(feats, l1)
    net["h1_b"] = take("<i4", l2)
    net["h1_w"] = take("i1", l2 * pad(2 * l1)).reshape(l2, pad(2 * l1))[:, : 2 * l1]
    net["h2_b"] = take("<i4", l3)
    net["h2_w"] = take("i1", l3 * pad(l2)).reshape(l3, pad(l2))[:, :l2]
    net["out_b"] = int(take("<i4", 1)[0])
    net["out_w"] = take("i1", pad(l3))[:l3]
    assert off == len(data)
    return net


def int_eval(net, us, them):
    """Integer evaluation (without the handcrafted part) from the side to
    move's and the opponent's feature lists, as `QNnue::output` computes it.
    i16 accumulators wrap in Rust; they stay far from the limits here."""
    s0, s1, s2, s3 = net["shifts"]
    acc = [net["ft_b"] + net["ft_w"][np.asarray(f, dtype=np.int64)].sum(0) for f in (us, them)]
    assert all(np.abs(a).max() <= 32767 for a in acc), "accumulator out of i16 range"
    x = np.concatenate([np.clip(a >> s0, 0, 127) for a in acc])
    h1 = np.clip((net["h1_w"] @ x + net["h1_b"]) >> s1, 0, 127)
    h2 = np.clip((net["h2_w"] @ h1 + net["h2_b"]) >> s2, 0, 127)
    o = int(net["out_w"] @ h2 + net["out_b"])
    num, den = o * int(round(net["scale"])), 127 << s3
    q = abs(num) // den
    return -q if num < 0 else q


def intref(args):
    net = read_qnq1(args.intref)
    bad = n = 0
    for line in open(args.check):
        r = json.loads(line)
        want = r["nnue"] - (r["handcrafted"] if net["residual"] else 0)
        got = int_eval(net, r["us"], r["them"])
        n += 1
        if got != want:
            bad += 1
            if bad < 5:
                print("mismatch", n, got, want)
    print(f"intref: {n} rows, {bad} mismatches")


def train(args):
    torch.manual_seed(args.seed)
    torch.set_num_threads(args.threads)
    rows = load_rows(args.data, args.residual, args.rules)
    if args.max_abs_score:
        rows = rows[np.abs(rows["score"].astype(np.int32)) <= args.max_abs_score]
    n_val = max(1, int(len(rows) * args.val_fraction))
    # Rows are in game order; the tail is a game-disjoint validation set (up to one game).
    val, rows = rows[-n_val:], rows[:-n_val]
    print(f"train rows {len(rows)} val rows {len(val)}", flush=True)
    val_t = batch_tensors(val[: args.val_rows])
    if args.residual:
        _, vs, vr, vh = val_t
        print(f"handcrafted only: val {huber(vh, target_of(vs, vr, args.lam, args.clip), args.clip).item():.5f} mae {(vh - vs).abs().mean().item():.1f}", flush=True)
    model = Net(args.l1, args.l2, args.l3)
    if args.residual:
        with torch.no_grad():
            model.out.weight.zero_()
            model.out.bias.zero_()
    if args.init:
        model.load_state_dict(torch.load(args.init))
    steps = args.steps or max(1, int(args.epochs * len(rows) / args.batch))
    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=args.weight_decay)
    best = (math.inf, -1)
    t0 = time.time()
    rng = np.random.default_rng(args.seed)

    def evaluate():
        model.eval()
        with torch.no_grad():
            inp, score, result, hc = val_t
            pred = model(*inp) + hc
            t = target_of(score, result, args.lam, args.clip)
            loss = huber(pred, t, args.clip).item()
            mae = (pred - score).abs().mean().item()
        model.train()
        return loss, mae

    for step in range(1, steps + 1):
        frac = step / steps
        lr = args.lr * (args.lr_floor + (1 - args.lr_floor) * 0.5 * (1 + math.cos(math.pi * frac)))
        if step <= args.warmup:
            lr *= step / args.warmup
        for g in opt.param_groups:
            g["lr"] = lr
        idx = rng.integers(0, len(rows), args.batch)
        inp, score, result, hc = batch_tensors(rows[idx])
        pred = model(*inp) + hc
        loss = huber(pred, target_of(score, result, args.lam, args.clip), args.clip)
        opt.zero_grad(set_to_none=True)
        loss.backward()
        opt.step()
        with torch.no_grad():
            model.ft.weight[PAD].zero_()
        if step % args.eval_every == 0 or step == steps:
            vl, mae = evaluate()
            print(f"step {step}/{steps} lr {lr:.2e} train {loss.item():.5f} val {vl:.5f} mae {mae:.1f} {time.time() - t0:.0f}s", flush=True)
            if vl < best[0]:
                best = (vl, step)
                torch.save(model.state_dict(), f"{args.out}.best.pt")
                export(model, f"{args.out}.best.qnn", args.residual)
            if args.snapshot_every and step % args.snapshot_every == 0:
                torch.save(model.state_dict(), f"{args.out}.s{step}.pt")
                export(model, f"{args.out}.s{step}.qnn", args.residual)
    torch.save(model.state_dict(), f"{args.out}.pt")
    export(model, f"{args.out}.qnn", args.residual)
    print(json.dumps({"best_val": best[0], "best_step": best[1], "steps": steps, "out": args.out}))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data", nargs="+")
    ap.add_argument("--out", default="qnet")
    ap.add_argument("--l1", type=int, default=128)
    ap.add_argument("--weight-decay", type=float, default=0.0)
    ap.add_argument("--l2", type=int, default=32)
    ap.add_argument("--l3", type=int, default=32)
    ap.add_argument("--batch", type=int, default=4096)
    ap.add_argument("--epochs", type=float, default=4.0)
    ap.add_argument("--steps", type=int, default=0)
    ap.add_argument("--lr", type=float, default=1.5e-3)
    ap.add_argument("--lr-floor", type=float, default=0.0333)
    ap.add_argument("--warmup", type=int, default=64)
    ap.add_argument("--lam", type=float, default=1.0, help="score weight; the rest is the game result")
    ap.add_argument("--clip", type=float, default=3000.0)
    ap.add_argument("--max-abs-score", type=int, default=0)
    ap.add_argument("--val-fraction", type=float, default=0.02)
    ap.add_argument("--val-rows", type=int, default=50000)
    ap.add_argument("--eval-every", type=int, default=250)
    ap.add_argument("--snapshot-every", type=int, default=0)
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--rules", type=int, nargs="+", default=[108], help="rule ids to train on")
    ap.add_argument("--residual", action="store_true", help="learn a correction to the handcrafted eval (needs .hc files)")
    ap.add_argument("--init", help="state dict to start from (or to compare in --check)")
    ap.add_argument("--check", help="features JSONL from haitaka_cli json features")
    ap.add_argument("--intref", help="QNQ1 network to evaluate bit-exactly against --check")
    args = ap.parse_args()
    if args.intref:
        intref(args)
    elif args.check:
        check(args)
    else:
        train(args)


if __name__ == "__main__":
    main()
