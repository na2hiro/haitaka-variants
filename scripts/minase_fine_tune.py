#!/usr/bin/env python3
"""Fine-tune a Minase MNUE v5 network (Chu shogi, 128 direct SCReLU) on the
`.feat` rows of `haitaka_cli json nnue-generate` (feature `chushogi,classical-nnue`).

The published nets are CC BY 4.0 by stepney141
(https://huggingface.co/stepney141/minase-nets); credit them for derived nets.

  minase_fine_tune.py train --net nnue.bin --train g1/data.feat --val val/data.feat --out DIR
  minase_fine_tune.py check --net nnue.bin --val val/data.feat
"""
import argparse, hashlib, json, math, struct, time
from pathlib import Path
import numpy as np
import torch

HEADER, SQUARES, STATES_N, WIDTH = 192, 144, 47, 128
FEATURES = 2 * STATES_N * SQUARES + SQUARES
ROW = 96
# Minase piece states in the order of Haitaka's CHU_PIECES (see minase_nnue.rs).
STATES = [29, 31, 43, 44, 35, 36, 11, 37, 38, 20, 39, 42, 40, 32, 41, 45, 46, 30, 33, 34, 10, 17, 22,
          5, 7, 8, 9, 27, 28, 21, 4, 6, 23, 26, 20, 10, 12, 25, 24]
DTYPE = np.dtype([("score", "<i2"), ("ply", "<u2"), ("stm", "u1"), ("bucket", "u1"), ("n", "u1", 2),
                  ("result", "i1"), ("pad", "u1", 3), ("rows", "<u2", (2, ROW))])
assert DTYPE.itemsize == 396


def feature_table():
    """Haitaka's piece-ID row -> Minase's P-type feature, for each perspective."""
    table = np.zeros((2, len(STATES) * 2 * SQUARES), np.int64)
    for side in range(2):
        for kind, state in enumerate(STATES):
            for enemy in range(2):
                for oriented in range(SQUARES):
                    square = oriented if side == 0 else SQUARES - 1 - oriented
                    file, rank = 11 - square // 12, square % 12
                    rank = 11 - rank if side == 0 else rank
                    table[side, (kind * 2 + enemy) * SQUARES + oriented] = (
                        (enemy * STATES_N + state) * SQUARES + rank * 12 + file)
    return table


class Net(torch.nn.Module):
    """Parameters in the file's integer units, divided by `UNIT` per tensor so
    one learning rate moves each by a comparable amount."""
    UNIT = {"weights": 127.0, "bias": 127.0, "output": 4096.0, "output_bias": 127.0 * 4096.0, "linear": 8 * 1000.0}

    def __init__(self, raw):
        super().__init__()
        self.raw = raw
        assert raw[:8] == b"MNUE\x05\0\0\0"
        self.scale = round(struct.unpack_from("<f", raw, 108)[0] * 65536 / (127 * 4096))
        at = HEADER
        def take(dtype, *shape):
            nonlocal at
            a = np.frombuffer(raw, dtype, int(np.prod(shape)), at).reshape(shape)
            at += a.nbytes
            return a
        linear = take("<i2", FEATURES, 2)
        self.values_at = at
        take("<i4", STATES_N)
        parts = {"linear": linear, "weights": take("<i2", FEATURES, WIDTH), "bias": take("<i4", WIDTH),
                 "output": take("<i2", 2, WIDTH), "output_bias": take("<i4", 1)}
        assert at == len(raw)
        for name, a in parts.items():
            setattr(self, name, torch.nn.Parameter(torch.tensor(a.astype(np.float32)) / self.UNIT[name]))

    def forward(self, hot, stm, pieces):
        # hot: (batch, perspective, features) multi-hot
        hidden = (hot @ self.weights + self.bias).clamp(0, 1)
        linear = hot @ self.linear * self.UNIT["linear"]
        i = torch.arange(len(stm), device=stm.device)
        us, them = hidden[i, stm], hidden[i, 1 - stm]
        phase = (pieces - 2).clamp(0, 90).float()
        lin = linear[i, stm]
        tapered = (phase * lin[:, 0] + (90 - phase) * lin[:, 1]) / 720
        # value*value >> 7 in integers is 126 * v^2 for v = value / 127.
        out = (us ** 2 @ self.output[0] + them ** 2 @ self.output[1]) * (127 * 127 / 128 * 4096)
        out = out + self.output_bias[0] * self.UNIT["output_bias"]
        return tapered + out * self.scale / 65536

    def clip(self):
        with torch.no_grad():
            self.weights.clamp_(-1016 / 127, 1016 / 127)
            self.bias.clamp_(-1016 / 127, 1016 / 127)
            self.output.clamp_(-2, 2)

    def to_bytes(self):
        def ints(name, dtype):
            a = torch.round(getattr(self, name).detach().cpu().double() * self.UNIT[name]).numpy()
            return a.astype(dtype).tobytes()
        body = (ints("linear", "<i2") + self.raw[self.values_at:self.values_at + 4 * STATES_N]
                + ints("weights", "<i2") + ints("bias", "<i4") + ints("output", "<i2") + ints("output_bias", "<i4"))
        head = bytearray(self.raw[:HEADER])
        head[144:176] = hashlib.sha256(body).digest()
        out = bytes(head) + body
        assert len(out) == len(self.raw)
        return out


def quiet_rows(data, quiet):
    """The rows, or with `quiet` those whose played move captured nothing: the
    game's next row then follows directly with as many pieces."""
    if not quiet:
        return np.array(data)
    ply, count = data["ply"].astype(np.int32), data["n"][:, 0].astype(np.int32)
    keep = np.zeros(len(data), bool)
    keep[:-1] = (ply[1:] == ply[:-1] + 1) & (count[1:] == count[:-1])
    print(json.dumps({"quietShare": round(float(keep.mean()), 3)}), flush=True)
    return data[keep]


class Rows:
    def __init__(self, paths, device, max_abs_score, quiet=False):
        data = np.concatenate([quiet_rows(np.memmap(p, DTYPE, "r"), quiet) for p in paths.split(",")])
        if max_abs_score:
            data = data[np.abs(data["score"].astype(np.int32)) < max_abs_score]
        self.data, self.device = data, device
        self.table = torch.from_numpy(feature_table()).to(device)

    def __len__(self):
        return len(self.data)

    def batch(self, index):
        d = self.data[index]
        to = lambda a, t: torch.from_numpy(a.astype(t)).to(self.device)
        rows, count = to(d["rows"], np.int64), to(d["n"], np.int64)
        features = torch.stack([self.table[side][rows[:, side].clamp(max=self.table.shape[1] - 1)] for side in range(2)], 1)
        mask = torch.arange(ROW, device=self.device) < count[..., None]
        hot = torch.zeros(len(d), 2, FEATURES, device=self.device)
        hot.scatter_add_(2, features * mask, mask.float())
        return hot, to(d["stm"], np.int64), count[:, 0], to(d["score"], np.float32), to(d["result"], np.float32)


def losses(net, rows, args, limit=1 << 18, size=2048):
    """Mean score loss, result loss (log loss) and absolute error over the first rows."""
    total, n = np.zeros(3), 0
    with torch.no_grad():
        for start in range(0, min(limit, len(rows)), size):
            hot, stm, pieces, score, result = rows.batch(np.arange(start, min(start + size, len(rows), limit)))
            pred = net(hot, stm, pieces)
            p, q, r = torch.sigmoid(pred / args.k), torch.sigmoid(score / args.k), (result + 1) / 2
            ll = -(r * torch.log(p.clamp(1e-6)) + (1 - r) * torch.log((1 - p).clamp(1e-6)))
            total += [((p - q) ** 2).sum().item(), ll.sum().item(), (pred - score).abs().sum().item()]
            n += len(stm)
    return dict(zip(["score", "result", "mae"], (total / n).round(6).tolist()))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("action", choices=["train", "check"])
    ap.add_argument("--net", required=True)
    ap.add_argument("--train")
    ap.add_argument("--val", required=True)
    ap.add_argument("--out")
    ap.add_argument("--device", default="mps")
    ap.add_argument("--k", type=float, default=1700.0, help="score per logit of the win probability")
    ap.add_argument("--lam", type=float, default=0.7, help="weight of the search score against the game result")
    ap.add_argument("--lr", type=float, default=3e-4)
    ap.add_argument("--batch", type=int, default=8192)
    ap.add_argument("--steps", type=int, default=3000)
    ap.add_argument("--save-every", type=int, default=1000)
    ap.add_argument("--max-abs-score", type=int, default=12000)
    ap.add_argument("--quiet", action="store_true", help="drop positions where the played move captures")
    ap.add_argument("--only", help="comma-separated parameters to train (default: all)")
    ap.add_argument("--seed", type=int, default=1)
    args = ap.parse_args()
    raw = Path(args.net).read_bytes()
    net = Net(raw).to(args.device)
    assert net.to_bytes() == raw, "the unmodified network does not round-trip"
    val = Rows(args.val, args.device, args.max_abs_score, args.quiet)
    print(json.dumps({"step": 0, **losses(net, val, args)}), flush=True)
    if args.action == "check":
        hot, stm, pieces, score, _ = val.batch(np.arange(4096))
        pred = net(hot, stm, pieces)
        for p, s in list(zip(pred.tolist(), score.tolist()))[:12]:
            print(round(p), round(s))
        print("correlation", torch.corrcoef(torch.stack([pred.cpu().double(), score.cpu().double()]))[0, 1].item())
        return
    train = Rows(args.train, args.device, args.max_abs_score, args.quiet)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "args.json").write_text(json.dumps(vars(args), indent=1))
    if args.only:
        for name, p in net.named_parameters():
            p.requires_grad_(name in args.only.split(","))
    optimizer = torch.optim.Adam(net.parameters(), lr=args.lr, betas=(0.9, 0.999))
    schedule = torch.optim.lr_scheduler.LambdaLR(
        optimizer, lambda s: min(1, (s + 1) / 100) * (0.05 + 0.95 * (1 + math.cos(math.pi * s / args.steps)) / 2))
    rng, start, order, at = np.random.default_rng(args.seed), time.time(), None, 0
    running = 0.0
    for step in range(1, args.steps + 1):
        if order is None or at + args.batch > len(order):
            order, at = rng.permutation(len(train)), 0
        hot, stm, pieces, score, result = train.batch(np.sort(order[at:at + args.batch]))
        at += args.batch
        target = args.lam * torch.sigmoid(score / args.k) + (1 - args.lam) * (result + 1) / 2
        loss = ((torch.sigmoid(net(hot, stm, pieces) / args.k) - target) ** 2).mean()
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
        schedule.step()
        net.clip()
        running += loss.detach()
        if step % args.save_every == 0 or step == args.steps:
            print(json.dumps({"step": step, "train": round(float(running) / args.save_every, 6), **losses(net, val, args),
                              "sec": round(time.time() - start)}), flush=True)
            running = 0.0
            (out / f"step{step}.bin").write_bytes(net.to_bytes())


main()
