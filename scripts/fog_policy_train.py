#!/usr/bin/env python3
"""Train the move model of Gorimuchu shogi on `haitaka_cli json fog-decisions`.

The logit of a move is a sum of weights of hand-made features (as fitted by
`json fog-policy`) plus the product of a hidden layer over the mover's view and
the vectors of the move's target and source.

    python scripts/fog_policy_train.py --train g1:0,g2:1 --val v:1 --init p.bin --out net.bin

The number after a file is the style of the players in it: they are told apart
by an input, and the engine finds out during a game whom its opponent resembles.
"""
import argparse, json, struct, time
import numpy as np, torch

STYLE, STYLES = 2557, 16
INPUTS, TARGETS, SOURCES, FEATURES = STYLE + STYLES, 21 * 81, 14 * 81 + 7, 9321
ACTIVE = 9


class Decisions:
    def __init__(self, paths):
        self.parts = []
        for path in paths.split(","):
            path, _, style = path.partition(":")
            words = np.memmap(path + ".u16", dtype="<u2", mode="r")
            index = np.fromfile(path + ".idx", dtype="<u8").astype(np.int64)
            self.parts.append((words, np.append(index, len(words)), STYLE + int(style or 0)))
        self.sizes = np.array([len(index) - 1 for _, index, _ in self.parts])
        self.n = int(self.sizes.sum())
        self.starts = np.concatenate([[0], np.cumsum(self.sizes)])

    def batch(self, ids, device):
        """Flat tensors: inputs and their owners, moves and their owners."""
        rows, owners, moves, movers, played = [], [], [], [], []
        base = 0
        for k, i in enumerate(ids):
            part = int(np.searchsorted(self.starts, i, side="right")) - 1
            words, index, style = self.parts[part]
            j = i - self.starts[part]
            d = np.asarray(words[index[j]:index[j + 1]])
            inputs, count, choice = int(d[0]), int(d[1]), int(d[2])
            rows.append(np.append(d[3:3 + inputs], style))
            owners.append(np.full(inputs + 1, k))
            moves.append(d[3 + inputs:].reshape(count, 2 + ACTIVE))
            movers.append(np.full(count, k))
            played.append(base + choice)
            base += count
        to = lambda a: torch.from_numpy(np.concatenate(a).astype(np.int64)).to(device)
        return to(rows), to(owners), to(moves), to(movers), torch.tensor(played, device=device), len(ids)


class Net(torch.nn.Module):
    def __init__(self, hidden, linear):
        super().__init__()
        self.linear = torch.nn.Parameter(torch.cat([linear, torch.zeros(1)]))
        self.inputs = torch.nn.Parameter(torch.randn(INPUTS, hidden) * 0.05)
        self.bias = torch.nn.Parameter(torch.full((hidden,), 0.3))
        self.targets = torch.nn.Parameter(torch.randn(TARGETS, hidden) * 0.02)
        self.sources = torch.nn.Parameter(torch.randn(SOURCES, hidden) * 0.02)

    def forward(self, batch):
        rows, owners, moves, movers, played, n = batch
        # The entry for "no feature" stays zero.
        linear = torch.cat([self.linear[:-1], self.linear.new_zeros(1)])
        sums = self.bias.expand(n, -1).index_add(0, owners, self.inputs[rows])
        hidden = sums.clamp(0, 1)
        vectors = self.targets[moves[:, 0]] + self.sources[moves[:, 1]]
        logits = (hidden[movers] * vectors).sum(1) + linear[moves[:, 2:]].sum(1)
        # Log-softmax over the moves of each decision.
        best = torch.full((n,), -1e9, device=logits.device).scatter_reduce(0, movers, logits.detach(), "amax")
        total = torch.zeros(n, device=logits.device).index_add(0, movers, (logits - best[movers]).exp())
        chosen = logits[played] - best - total.log()
        return chosen, logits[played] >= best


def write(net, path, styles):
    """Hidden-layer matrices as bytes with one scale each, the rest as floats."""
    with open(path, "wb") as out:
        out.write(b"FOGP0002" + struct.pack("<II", net.bias.numel(), styles))
        out.write(net.linear[:-1].detach().cpu().numpy().astype("<f4").tobytes())
        out.write(net.bias.detach().cpu().numpy().astype("<f4").tobytes())
        for matrix in (net.inputs, net.targets, net.sources):
            values = matrix.detach().cpu().numpy()
            scale = float(np.abs(values).max()) / 127
            out.write(struct.pack("<f", scale))
            out.write(np.round(values / scale).astype(np.int8).tobytes())


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--train", required=True)
    a.add_argument("--val", required=True)
    a.add_argument("--init", required=True, help="a policy written by fog-policy")
    a.add_argument("--out", required=True)
    a.add_argument("--hidden", type=int, default=64)
    a.add_argument("--batch", type=int, default=1024)
    a.add_argument("--steps", type=int, default=3000)
    a.add_argument("--lr", type=float, default=2e-3)
    a.add_argument("--device", default="mps")
    a.add_argument("--resume", help="start from this checkpoint")
    a = a.parse_args()
    torch.manual_seed(1)
    train, val = Decisions(a.train), Decisions(a.val)
    linear = np.frombuffer(open(a.init, "rb").read()[8:], dtype="<f4").copy()
    assert len(linear) == FEATURES, len(linear)
    net = Net(a.hidden, torch.from_numpy(linear))
    if a.resume:
        net.load_state_dict(torch.load(a.resume))
    net = net.to(a.device)
    optimizer = torch.optim.Adam([
        {"params": [net.inputs, net.bias, net.targets, net.sources], "lr": a.lr},
        {"params": [net.linear], "lr": a.lr}])
    schedule = torch.optim.lr_scheduler.OneCycleLR(optimizer, [a.lr, a.lr], total_steps=a.steps, pct_start=0.1)
    rng = np.random.default_rng(1)
    held = np.sort(np.random.default_rng(2).choice(val.n, min(val.n, 16384), replace=False))

    def measure():
        with torch.no_grad():
            parts = [net(val.batch(held[i:i + a.batch], a.device)) for i in range(0, len(held), a.batch)]
        return (torch.cat([p[0] for p in parts]).mean().item(),
                torch.cat([p[1] for p in parts]).float().mean().item())

    print(json.dumps({"train": train.n, "val": val.n, "start": measure()}), flush=True)
    started, running = time.time(), []
    for step in range(1, a.steps + 1):
        # Neighbors in the file share a page; a few runs per batch are plenty.
        ids = (rng.integers(0, train.n, a.batch // 8)[:, None] + np.arange(8)[None] * 11).ravel() % train.n
        loss = -net(train.batch(ids, a.device))[0].mean()
        optimizer.zero_grad()
        loss.backward()
        optimizer.step()
        schedule.step()
        running.append(loss.detach())
        if step % 500 == 0 or step == a.steps:
            ll, first = measure()
            print(json.dumps({"step": step, "train": -torch.stack(running).mean().item(), "val": ll, "first": first,
                              "seconds": round(time.time() - started)}), flush=True)
            running = []
    torch.save(net.state_dict(), a.out + ".pt")
    write(net, a.out, 1 + max(style for _, _, style in train.parts) - STYLE)


if __name__ == "__main__":
    main()
