#!/usr/bin/env python3
"""Train a small NNUE for a rule with few games of very uneven length (Taikyoku
Shogi) on game results. It shares the model, the data and the export with
small_net_train.py and differs in four ways:

- the target is the game result (or, with --lam, a blend with the search score),
  since searches of the handcrafted evaluation score almost like the evaluation
  itself;
- one weight row per kind of piece is shared by its zones and folded into them
  on export;
- piece values and the output layer move --gain times faster, since scores here
  run to tens of thousands;
- a game counts as at most --per-game rows an epoch, so long games do not
  dominate.

  python taikyoku_net_train.py --json-layout layout.json --zones 95 \\
      --train g1/data.feat,g2/data.feat --val v/data.feat --out runs/x \\
      --per-game 64 --batch 8192 --steps 512 --ranger-dir ~/smallnet
"""

import argparse
import json
import math
import os
import sys
import time

import numpy as np
import torch

import small_net_train as T

ap = argparse.ArgumentParser()
for name in ("train", "val", "out", "json-layout", "ranger-dir"):
    ap.add_argument("--" + name, required=True)
ap.add_argument("--zones", type=int, required=True, help="feature squares per kind of piece")
ap.add_argument("--l1", type=int, default=128)
ap.add_argument("--device", default="mps")
ap.add_argument("--loss", choices=["bce", "huber"], default="bce")
ap.add_argument("--lam", type=float, default=0.0, help="score weight in the bce target (0 = result only)")
ap.add_argument("--k", type=float, default=12000.0, help="sigmoid scale of the bce loss")
ap.add_argument("--psqt-only", action="store_true")
ap.add_argument("--steps", type=int, default=512)
ap.add_argument("--batch", type=int, default=8192)
ap.add_argument("--lr", type=float, default=5e-4)
ap.add_argument("--eval-every", type=int, default=128)
ap.add_argument("--seed", type=int, default=1)
ap.add_argument("--start", help="checkpoint to continue from")
ap.add_argument("--per-game", type=int, default=0, help="a game counts as at most this many rows an epoch")
ap.add_argument("--gain", type=float, default=60.0, help="how much faster the piece values and the output layer move")
a = ap.parse_args()
sys.path.insert(0, os.path.expanduser(a.ranger_dir))
import ranger  # noqa: E402

ZONES, L1, dev = a.zones, a.l1, a.device
os.makedirs(a.out, exist_ok=True)
T.configure("anhoku")
T.FAMILY = "classical"
T.DEVICE = dev
T.CLASSICAL_LAYOUT = json.load(open(a.json_layout))
torch.manual_seed(a.seed)


class Net(T.SmallNet):
    def __init__(self):
        super().__init__(L1, a.seed, "handcrafted")
        self.kind = torch.nn.Parameter(torch.zeros(len(self.ft.weight) // ZONES, L1 + 8))
        self.register_buffer("base", self.ft.weight.detach()[:, L1:].clone())
        self.register_buffer("scale", torch.cat([torch.ones(L1), torch.full((8,), a.gain)]))
        with torch.no_grad():
            self.ft.weight[:, L1:] = 0

    def weight(self):
        w = (self.ft.weight + self.kind.repeat_interleave(ZONES, 0)) * self.scale
        return torch.cat([w[:, :L1], w[:, L1:] + self.base], 1)

    def clip_(self):
        with torch.no_grad():
            self.h1.weight.clamp_(-127 / 64, 127 / 64)
            self.h2.weight.clamp_(-127 / 64, 127 / 64)
            self.out.weight.clamp_(-127 * 127 / 9600 / a.gain, 127 * 127 / 9600 / a.gain)

    def forward(self, black, nb, white, nw, stm, bucket):
        w = self.weight()
        ab = T.DenseBag.apply(w, black, nb)
        aw = T.DenseBag.apply(w, white, nw)
        first = (stm == 0).unsqueeze(1)
        us = torch.where(first, ab, aw)
        them = torch.where(first, aw, ab)
        psqt = (us[:, L1:].gather(1, bucket[:, None]) - them[:, L1:].gather(1, bucket[:, None])).squeeze(1) / 2
        if a.psqt_only:
            return psqt * T.NNUE2SCORE
        x = torch.clamp(torch.cat([us[:, :L1], them[:, :L1]], 1) + torch.cat([self.ft_bias, self.ft_bias]), 0.0, 1.0)
        rows = torch.arange(len(bucket), device=bucket.device)
        h = torch.clamp(self.h1(x).view(-1, T.LAYER_STACKS, T.L2)[rows, bucket], 0.0, 1.0)
        h = torch.clamp(self.h2(h).view(-1, T.LAYER_STACKS, T.L3)[rows, bucket], 0.0, 1.0)
        return (self.out(h)[rows, bucket] * a.gain + psqt) * T.NNUE2SCORE


def aim(pred, score):
    """A score at the clip says at least that much."""
    over = (score.abs() >= T.SCORE_CLIP) & (pred * score.sign() > T.SCORE_CLIP)
    return torch.where(over, pred.detach(), score)


def loss_fn(pred, score, result):
    t = aim(pred, score)
    if a.loss == "huber":
        e = (pred - t) / T.SCORE_CLIP
        b = e.abs()
        return torch.where(b <= 0.1, 0.5 * e * e, 0.1 * (b - 0.05)).mean()
    p = a.lam * torch.sigmoid(t / a.k) + (1 - a.lam) * (result + 1) / 2
    return torch.nn.functional.binary_cross_entropy_with_logits(pred / a.k, p)


def predict(m, d):
    out = []
    with torch.no_grad():
        for i in range(0, d.n, 32768):
            out.append(m(*d.batch(torch.arange(i, min(i + 32768, d.n)))[:-1]).cpu())
    return torch.cat(out)


KS = [6000.0, 9000.0, 12000.0, 18000.0, 27000.0, 40000.0, 60000.0]


def report(m, d):
    p = predict(m, d)
    ok = d.result != 0
    r = (d.result + 1) / 2
    ply = d.ply
    o = {}
    bce = lambda sel, k: torch.nn.functional.binary_cross_entropy_with_logits(p[sel] / k, r[sel]).item()
    ls = [bce(ok, k) for k in KS]
    o["result"] = round(min(ls), 5)
    o["bestK"] = KS[int(np.argmin(ls))]
    for lo, hi in ((0, 50), (50, 200), (200, 1500)):
        s = ok & (ply >= lo) & (ply < hi)
        o[f"sign{lo}"] = round(((p[s] > 0) == (r[s] > 0.5)).float().mean().item(), 4)
        o[f"r{lo}"] = round(min(bce(s, k) for k in KS), 4)
    o["mae"] = round((p.clamp(-12000, 12000) - d.score).abs().mean().item(), 1)
    return o


def load(paths):
    d = T.FeatureSet(paths)
    d.ply = torch.from_numpy(
        np.concatenate(
            [np.memmap(p, dtype=T.row_dtype("classical"), mode="r")["ply"].astype(np.int64) for p in paths.split(",")]
        )
    )
    return d


tr, va = load(a.train), load(a.val)
m = Net()
if a.start:
    m.load_state_dict(torch.load(a.start))
m.to(dev)
big = [m.ft.weight, m.ft_bias] + [m.kind]
hidden = [*m.h1.parameters(), *m.h2.parameters()]
last = [*m.out.parameters()]
opt = ranger.Ranger(
    [{"params": big, "lr": a.lr}]
    + ([] if a.psqt_only else [{"params": hidden, "lr": a.lr}, {"params": last, "lr": a.lr * 0.1}]),
    betas=(0.9, 0.999),
    eps=1e-7,
    gc_loc=False,
    use_gc=False,
)
sched = torch.optim.lr_scheduler.LambdaLR(
    opt,
    lambda s: (
        (s + 1) / 64
        if s < 64
        else 0.0333 + 0.9667 * 0.5 * (1 + math.cos(math.pi * min(1, (s - 64) / max(1, a.steps - 64))))
    ),
)
print(json.dumps({"rows": tr.n, "val": va.n, "args": vars(a)}), flush=True)
print(json.dumps({"step": 0, **report(m, va)}), flush=True)
new = np.r_[True, tr.ply.numpy()[1:] <= tr.ply.numpy()[:-1]]
game = np.cumsum(new) - 1
length = np.bincount(game)[game]
keep = torch.from_numpy(np.minimum(1, (a.per_game or 1 << 30) / length))
size = int(keep.sum())
print("rows an epoch", size, "games", int(new.sum()), flush=True)


def order():
    chosen = torch.nonzero(torch.rand(tr.n, generator=g, dtype=torch.float64) < keep)[:, 0]
    return chosen[torch.randperm(len(chosen), generator=g)]


g = torch.Generator().manual_seed(a.seed + 1)
perm, pos, t0, run = [], 0, time.time(), []
for step in range(1, a.steps + 1):
    if pos + a.batch > len(perm):
        perm, pos = order(), 0
    idx = perm[pos : pos + a.batch]
    pos += a.batch
    *inp, score = tr.batch(idx)
    loss = loss_fn(m(*inp), score, tr.result[idx].to(dev))
    opt.zero_grad(set_to_none=True)
    loss.backward()
    opt.step()
    sched.step()
    m.clip_()
    run.append(loss.detach())
    if step % a.eval_every == 0 or step == a.steps:
        print(
            json.dumps(
                {
                    "step": step,
                    "train": round(torch.stack(run).mean().item(), 6),
                    **report(m, va),
                    "sec": round(time.time() - t0),
                }
            ),
            flush=True,
        )
        run = []
        torch.save(T.cpu_state(m), f"{a.out}/last.pt")
m.to("cpu")
with torch.no_grad():
    m.ft.weight.copy_(m.weight())
    m.kind.zero_()
    m.out.weight.mul_(a.gain)
    m.out.bias.mul_(a.gain)
    if a.psqt_only:
        m.ft.weight[:, :L1] = 0
        m.out.weight.zero_()
        m.out.bias.zero_()
name = os.path.basename(a.out)
print("wrote", T.export_nnue(m, f"{a.out}/{name}.nnue", name))
