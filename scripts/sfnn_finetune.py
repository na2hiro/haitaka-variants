#!/usr/bin/env python3
"""Fine-tune TuyouraOu11 micro (SFNN_ka2_2048_8_64_progress8) on variant self-play.

The network keeps the exact architecture and file format of nn.bin, so the result
loads through the existing SFNN path (haitaka_wasm::sfnn, sfnn_usi, Shogitter)
unchanged; only nn.bin differs and progress.bin is reused as is.

Inputs are rows written by `haitaka_learn sfnn-export-features` (180 bytes each).

Subcommands:
  roundtrip  parse nn.bin and write it back; the bytes must be identical.
  intref     integer reference of an nn.bin on feature rows; must equal the
             exported `eval` column for the model the rows were exported with.
  train      fine-tune from an nn.bin and write candidate nn.bin files.

Float units: the transformer weight w = stored/127 (the engine doubles stored
int16 values and clamps the accumulator to 0..254, i.e. 0..1 here); hidden
weights w = int8/64 and biases b = int32/(127*64), so a hidden output y equals
the engine's int32 output / 8128 and its clipped activation is clamp(y, 0, 1).
"""

import argparse
import json
import math
import struct
import time
from pathlib import Path

import numpy as np
import torch
from torch import nn

WIDTH = 2048
HALF = WIDTH // 2
FEATURES = 1791
ROWS = 42
STACKS = 8
L2, L3 = 8, 64
VERSION, NET_HASH, FT_HASH, STACK_HASH = 0x7AF32F16, 0x3C203B32, 0x5F134AB8, 0x6333718A
DESCRIPTION = (f"ModelType=SFNNWithoutPsqt;Features=K-A2(Friend)[{FEATURES}->{WIDTH}x2],"
               f"Network=SFNN-{WIDTH}{{LayerStack={STACKS}}}").encode()
MARKER = b"COMPRESSED_LEB128"
FV_SCALE = 24
Q = 127 * 64  # hidden output scale (8128)
C_T = 254 * 254 / 512 / 127  # transformer product in units of 1/127
C_SQ = Q * Q / 2 ** 19 / 127  # squared activation in units of 1/127
EVAL_PER_UNIT = Q / FV_SCALE
FT_STORED_MAX = 16383  # stored values are doubled into int16 by the engine

ROW_DTYPE = np.dtype([("score", "<i2"), ("ply", "<u2"), ("stm", "u1"), ("bucket", "u1"),
                      ("result", "i1"), ("pad", "u1"), ("eval", "<i4"), ("rows", "<u2", (2, ROWS))])
assert ROW_DTYPE.itemsize == 180


# ---- nn.bin ------------------------------------------------------------------
def read_leb(buf, pos, count):
    assert buf[pos:pos + len(MARKER)] == MARKER, "missing LEB128 marker"
    pos += len(MARKER)
    (length,) = struct.unpack_from("<I", buf, pos)
    pos += 4
    payload = buf[pos:pos + length]
    out = np.empty(count, dtype=np.int32)
    i = p = 0
    while i < count:
        v = shift = 0
        while True:
            b = payload[p]
            p += 1
            v |= (b & 127) << shift
            shift += 7
            if not b & 128:
                if b & 64:
                    v -= 1 << shift
                break
        out[i] = v
        i += 1
    assert p == length, "trailing LEB128 payload"
    return out, pos + length


def write_leb(values):
    out = bytearray()
    for v in values.tolist():
        while True:
            b = v & 127
            v >>= 7
            if (v == 0 and not b & 64) or (v == -1 and b & 64):
                out.append(b)
                break
            out.append(b | 128)
    return MARKER + struct.pack("<I", len(out)) + bytes(out)


def read_nn(path):
    buf = Path(path).read_bytes()
    version, net_hash, dlen = struct.unpack_from("<III", buf, 0)
    assert (version, net_hash) == (VERSION, NET_HASH), "not a micro nn.bin"
    pos = 12
    assert buf[pos:pos + dlen] == DESCRIPTION, "architecture description mismatch"
    pos += dlen
    assert struct.unpack_from("<I", buf, pos)[0] == FT_HASH
    pos += 4
    ft_bias, pos = read_leb(buf, pos, WIDTH)
    ft_w, pos = read_leb(buf, pos, WIDTH * FEATURES)
    stacks = []
    for _ in range(STACKS):
        assert struct.unpack_from("<I", buf, pos)[0] == STACK_HASH
        pos += 4
        layers = []
        for inputs, outputs in ((WIDTH, L2), (2 * L2, L3), (L3, 1)):
            stride = -(-inputs // 32) * 32
            b = np.frombuffer(buf, "<i4", outputs, pos).astype(np.int64)
            pos += 4 * outputs
            w = np.frombuffer(buf, "i1", stride * outputs, pos).reshape(outputs, stride)
            pos += stride * outputs
            assert not w[:, inputs:].any(), "nonzero padding"
            layers.append((b, w[:, :inputs].astype(np.int64)))
        stacks.append(layers)
    assert pos == len(buf), "trailing data"
    return {"ft_bias": ft_bias, "ft_w": ft_w.reshape(FEATURES, WIDTH), "stacks": stacks}


def write_nn(net, path):
    out = bytearray(struct.pack("<III", VERSION, NET_HASH, len(DESCRIPTION)) + DESCRIPTION)
    out += struct.pack("<I", FT_HASH)
    for name in ("ft_bias", "ft_w"):
        v = np.asarray(net[name]).reshape(-1)
        assert np.abs(v).max() <= FT_STORED_MAX, f"{name} out of range"
        out += write_leb(v)
    for layers in net["stacks"]:
        out += struct.pack("<I", STACK_HASH)
        for (b, w), inputs in zip(layers, (WIDTH, 2 * L2, L3)):
            stride = -(-inputs // 32) * 32
            assert -128 <= w.min() and w.max() <= 127 and np.abs(b).max() < 2 ** 31
            out += np.asarray(b, "<i4").tobytes()
            padded = np.zeros((w.shape[0], stride), dtype=np.int8)
            padded[:, :inputs] = w
            out += padded.tobytes()
    Path(path).write_bytes(bytes(out))
    return len(out)


# ---- integer reference ---------------------------------------------------------
def int_eval(net, rows, stm, bucket):
    """Bit-exact static evaluation (side to move) of feature rows, like haitaka_wasm::sfnn."""
    ft_w = (net["ft_w"].astype(np.int64) * 2)
    bias = net["ft_bias"].astype(np.int64) * 2
    out = np.empty(len(stm), dtype=np.int64)
    for n in range(len(stm)):
        halves = []
        for p in (stm[n], 1 - stm[n]):
            acc = (bias + ft_w[rows[n, p]].sum(0)).astype(np.int16).astype(np.int64)  # int16 wrap
            a = np.clip(acc, 0, 254)
            halves.append((a[:HALF] * a[HALF:]) >> 9)
        x = np.concatenate(halves)
        (b1, w1), (b2, w2), (b3, w3) = net["stacks"][bucket[n]]
        f = w1 @ x + b1
        act = np.concatenate([np.minimum((f * f) >> 19, 127), np.clip(f >> 6, 0, 127)])
        s = np.clip((w2 @ act + b2) >> 6, 0, 127)
        raw = int((w3 @ s + b3)[0])
        out[n] = max(-31753, min(31753, int(raw / FV_SCALE)))  # truncates toward zero
    return out


# ---- float model -----------------------------------------------------------------
class Sfnn(nn.Module):
    def __init__(self, net):
        super().__init__()
        self.ft = nn.EmbeddingBag(FEATURES, WIDTH, mode="sum")
        self.ft.weight.data = torch.tensor(net["ft_w"] / 127.0, dtype=torch.float32)
        self.ft_bias = nn.Parameter(torch.tensor(net["ft_bias"] / 127.0, dtype=torch.float32))
        st = net["stacks"]
        f32 = lambda a: torch.tensor(np.stack(a), dtype=torch.float32)
        self.w1 = nn.Parameter(f32([s[0][1] for s in st]) / 64)  # [8, 8, 2048]
        self.b1 = nn.Parameter(f32([s[0][0] for s in st]) / Q)
        self.w2 = nn.Parameter(f32([s[1][1] for s in st]) / 64)  # [8, 64, 16]
        self.b2 = nn.Parameter(f32([s[1][0] for s in st]) / Q)
        self.w3 = nn.Parameter(f32([s[2][1] for s in st]) / 64)  # [8, 1, 64]
        self.b3 = nn.Parameter(f32([s[2][0] for s in st]) / Q)

    def forward(self, rows, stm, bucket):
        n = len(stm)
        acc = [self.ft(rows[:, p]) + self.ft_bias for p in (0, 1)]
        t = [torch.clamp(a, 0, 1) for a in acc]
        t = [x[:, :HALF] * x[:, HALF:] * C_T for x in t]
        black_first = torch.cat(t, 1)
        white_first = torch.cat(t[::-1], 1)
        x = torch.where((stm == 0).unsqueeze(1), black_first, white_first)
        y = (x @ self.w1.reshape(STACKS * L2, WIDTH).T).reshape(n, STACKS, L2)
        y = y.gather(1, bucket.view(n, 1, 1).expand(n, 1, L2)).squeeze(1) + self.b1[bucket]
        act = torch.cat([torch.clamp(y * y * C_SQ, max=1.0), torch.clamp(y, 0, 1)], 1)
        w2 = self.w2[bucket]
        z = torch.clamp(torch.bmm(w2, act.unsqueeze(2)).squeeze(2) + self.b2[bucket], 0, 1)
        out = (self.w3[bucket].squeeze(1) * z).sum(1) + self.b3[bucket].squeeze(1)
        return out * EVAL_PER_UNIT

    def clip_(self):
        with torch.no_grad():
            lim = FT_STORED_MAX / 127
            self.ft.weight.clamp_(-lim, lim)
            self.ft_bias.clamp_(-lim, lim)
            for w in (self.w1, self.w2, self.w3):
                w.clamp_(-128 / 64, 127 / 64)

    def quantized(self):
        r = lambda t, s: np.rint(t.detach().numpy().astype(np.float64) * s).astype(np.int64)
        w1, b1, w2, b2, w3, b3 = (r(self.w1, 64), r(self.b1, Q), r(self.w2, 64), r(self.b2, Q),
                                  r(self.w3, 64), r(self.b3, Q))
        stacks = [[(b1[i], w1[i]), (b2[i], w2[i]), (b3[i], w3[i])] for i in range(STACKS)]
        return {"ft_bias": r(self.ft_bias, 127), "ft_w": r(self.ft.weight, 127), "stacks": stacks}


# ---- data -----------------------------------------------------------------------
class Rows:
    def __init__(self, paths, max_abs_score=None):
        parts = [np.fromfile(p, dtype=ROW_DTYPE) for p in str(paths).split(",")]
        rows = np.concatenate(parts)
        if max_abs_score:
            rows = rows[np.abs(rows["score"].astype(np.int32)) < max_abs_score]
        self.n = len(rows)
        self.score = torch.from_numpy(rows["score"].astype(np.float32))
        self.result = torch.from_numpy(rows["result"].astype(np.float32))
        self.eval = torch.from_numpy(rows["eval"].astype(np.float32))
        self.stm = torch.from_numpy(rows["stm"].astype(np.int64))
        self.bucket = torch.from_numpy(rows["bucket"].astype(np.int64))
        self.rows = torch.from_numpy(rows["rows"].astype(np.int32))
        self.raw = rows

    def batch(self, idx):
        return self.rows[idx], self.stm[idx], self.bucket[idx]


def target_prob(score, result, k, lam):
    p = torch.sigmoid(score / k)
    if lam < 1.0:
        p = lam * p + (1 - lam) * (result + 1) * 0.5
    return p


def evaluate(model, data, k, lam, batch=16384):
    model.eval()
    loss = mae = 0.0
    with torch.no_grad():
        for s in range(0, data.n, batch):
            idx = torch.arange(s, min(s + batch, data.n))
            pred = model(*data.batch(idx))
            tgt = target_prob(data.score[idx], data.result[idx], k, lam)
            loss += ((torch.sigmoid(pred / k) - tgt) ** 2).sum().item()
            mae += (pred - data.eval[idx]).abs().sum().item()
    model.train()
    return loss / data.n, mae / data.n


def cmd_roundtrip(args):
    net = read_nn(args.nn)
    write_nn(net, args.out)
    same = Path(args.nn).read_bytes() == Path(args.out).read_bytes()
    print(f"ft weights {net['ft_w'].min()}..{net['ft_w'].max()}, ft bias {net['ft_bias'].min()}..{net['ft_bias'].max()}")
    model = Sfnn(net)
    same_q = Path(args.nn).read_bytes() == (write_nn(model.quantized(), args.out + ".q") and Path(args.out + ".q").read_bytes())
    print(json.dumps({"identical": same, "identicalViaFloat": same_q}))
    if not (same and same_q):
        raise SystemExit(1)


def cmd_intref(args):
    net = read_nn(args.nn)
    data = np.fromfile(args.feat, dtype=ROW_DTYPE)[: args.limit]
    ev = int_eval(net, data["rows"].astype(np.int64), data["stm"].astype(np.int64), data["bucket"].astype(np.int64))
    mismatch = int((ev != data["eval"]).sum())
    model = Sfnn(net)
    with torch.no_grad():
        d = torch.from_numpy(data["rows"].astype(np.int32))
        pred = model(d, torch.from_numpy(data["stm"].astype(np.int64)), torch.from_numpy(data["bucket"].astype(np.int64))).numpy()
    print(json.dumps({"rows": len(data), "intMismatches": mismatch,
                      "floatMae": float(np.abs(pred - ev).mean()), "floatMaxErr": float(np.abs(pred - ev).max()),
                      "evalMeanAbs": float(np.abs(ev).mean())}))
    if mismatch:
        raise SystemExit(1)


def cmd_train(args):
    torch.manual_seed(args.seed)
    torch.set_num_threads(args.threads)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    train = Rows(args.train, args.max_abs_score)
    val = Rows(args.val)
    base = read_nn(args.nn)
    model = Sfnn(base)
    model.ft.weight.requires_grad_(args.ft_lr > 0)
    model.ft_bias.requires_grad_(args.ft_lr > 0)
    anchor = {n: p.detach().clone() for n, p in model.named_parameters()} if args.anchor > 0 else None
    groups = [{"params": [model.w1, model.b1, model.w2, model.b2, model.w3, model.b3], "lr": args.lr}]
    if args.ft_lr > 0:
        groups.append({"params": [model.ft.weight, model.ft_bias], "lr": args.ft_lr})
    opt = torch.optim.Adam(groups)
    total = args.steps
    warm = args.warmup

    def mult(s):
        if s < warm:
            return (s + 1) / warm
        t = min(1.0, (s - warm) / max(1, total - warm))
        return args.lr_floor + (1 - args.lr_floor) * 0.5 * (1 + math.cos(math.pi * t))

    sched = torch.optim.lr_scheduler.LambdaLR(opt, mult)
    log = []
    vloss, vmae = evaluate(model, val, args.k, args.lam)
    log.append({"step": 0, "valLoss": vloss, "valMaeVsBase": vmae})
    print(json.dumps(log[-1]), flush=True)
    gen = torch.Generator().manual_seed(args.seed + 1)
    perm, pos, step, running, rn = None, train.n, 0, 0.0, 0
    started = time.time()
    while step < total:
        if pos + args.batch > train.n:
            perm, pos = torch.randperm(train.n, generator=gen), 0
        idx = perm[pos:pos + args.batch]
        pos += args.batch
        pred = model(*train.batch(idx))
        tgt = target_prob(train.score[idx], train.result[idx], args.k, args.lam)
        loss = ((torch.sigmoid(pred / args.k) - tgt) ** 2).mean()
        if anchor is not None:
            loss = loss + args.anchor * sum(((p - anchor[n]) ** 2).sum() for n, p in model.named_parameters()
                                            if p.requires_grad)
        opt.zero_grad(set_to_none=True)
        loss.backward()
        opt.step()
        sched.step()
        model.clip_()
        running += loss.item()
        rn += 1
        step += 1
        if step % args.eval_every == 0 or step == total:
            vloss, vmae = evaluate(model, val, args.k, args.lam)
            log.append({"step": step, "trainLoss": running / rn, "valLoss": vloss, "valMaeVsBase": vmae,
                        "lr": sched.get_last_lr()[0], "elapsedSec": round(time.time() - started)})
            running, rn = 0.0, 0
            print(json.dumps(log[-1]), flush=True)
            if step in args.keep or step == total:
                size = write_nn(model.quantized(), out / f"step{step:06d}.nn.bin")
                print(f"wrote {out / f'step{step:06d}.nn.bin'} ({size} bytes)", flush=True)
    summary = {"args": {k: sorted(v) if isinstance(v, set) else v for k, v in vars(args).items() if k != "fn"}, "trainRows": train.n,
               "valRows": val.n, "log": log}
    (out / "summary.json").write_text(json.dumps(summary, indent=1))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(required=True)
    r = sub.add_parser("roundtrip")
    r.add_argument("--nn", required=True)
    r.add_argument("--out", required=True)
    r.set_defaults(fn=cmd_roundtrip)
    i = sub.add_parser("intref")
    i.add_argument("--nn", required=True)
    i.add_argument("--feat", required=True)
    i.add_argument("--limit", type=int, default=2000)
    i.set_defaults(fn=cmd_intref)
    t = sub.add_parser("train")
    t.add_argument("--nn", required=True, help="starting nn.bin")
    t.add_argument("--train", required=True, help="comma-separated feature files")
    t.add_argument("--val", required=True)
    t.add_argument("--out", required=True)
    t.add_argument("--steps", type=int, default=8192)
    t.add_argument("--batch", type=int, default=16384)
    t.add_argument("--lr", type=float, default=1e-4, help="hidden layers")
    t.add_argument("--ft-lr", type=float, default=0.0, help="transformer (0 = frozen)")
    t.add_argument("--lr-floor", type=float, default=0.05)
    t.add_argument("--warmup", type=int, default=64)
    t.add_argument("--k", type=float, default=600.0, help="sigmoid scale of scores")
    t.add_argument("--lam", type=float, default=1.0, help="score weight in the target (1 = score only)")
    t.add_argument("--anchor", type=float, default=0.0, help="L2 pull toward the starting weights")
    t.add_argument("--max-abs-score", type=int, default=None)
    t.add_argument("--eval-every", type=int, default=1024)
    t.add_argument("--keep", type=lambda s: {int(x) for x in s.split(",") if x}, default=set())
    t.add_argument("--seed", type=int, default=1)
    t.add_argument("--threads", type=int, default=8)
    t.set_defaults(fn=cmd_train)
    args = ap.parse_args()
    args.fn(args)


if __name__ == "__main__":
    main()
