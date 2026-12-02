# Haitaka Variants

Haitaka Variantsは、変則将棋AIやその機械学習に関するリポジトリです！これは`haitaka`というモダンで高速な本将棋の合法手生成エンジンを以下の点で拡張したものです。

- 現在は、安南、安北、安東西といった役割変化系のルールと、[5五将棋](./docs/minishogi.md)、[古将棋（禽・和・平安大・大など）](./docs/classical-stage4.md)に対応しています。 ([supported-rules.md](./docs/supported-rules.md))
  - bitboardを使用した高速な合法手生成ができ、手元のM4 Mac上におけるperftの計算では約1億NPS出ます。
  - ルールごとの拡張に当たってRustのfeature機能を使っているため、使用されないルール個別のコードはコンパイル時に取り除かれるため、拡張によるオーバーヘッドが少なくなっています。
- 簡単な反復深化alphabeta探索による思考
  - WebAssembly (WASM)にコンパイルしてブラウザ上で動かした場合、数十万NPS (ノード毎秒)読め、これだけで５秒以内に絞っても深さ５とか６まで読めるので安南初心者からすると結構強いAIになっています。
  - 現状、手書きの非常にナイーブな（合法手の数と駒得のみを用いた）評価関数となっています。
- NNUEモデルの学習と評価
  - **現在の方式（成功）: 玉の位置で分けない小型NNUE（KingFreeA+Donor、約2MB）を、CPUだけで自己対局から学習します。** 安北・安南・背面・対面・安東西・ネコ・ネコネコ・横ネコ・横ネコネコ・点鏡・天竺で、手書き評価に100ms/手で+270〜+502 Elo（安北は1秒/手で+244）勝ちました。学習記録は[docs/nnue-small-net-results.md](./docs/nnue-small-net-results.md)、採用したモデルとバージョン（v1.4 のような表記）の付け方は[docs/models.md](./docs/models.md)にあります。
  - 以前の方式: CUDAを用いて大きなNNUEモデル(HalfKAv2系、Fairy Stockfish互換)の学習を行うパイプライン。手書き評価にわずかに勝つところまででした（`docs/nnue-training-anhoku-v0.*`）。
  - 上記alphabeta思考の際にNNUEモデルによる評価を行うことができます。
- [将棋ったー](https://shogitter.com)上でのAI対局
  - 「将棋ったーAI」を対局相手として選択し、対局できるようになっています。
  - 個人的なビルドやNNUEモデルなどはマイページよりエンジン登録をすることにより、自分で対局相手として選択することができるようになります。
  - （今後は、学習したNNUEモデルを将棋ったー上で共有し、他のプレイヤーが対戦できるような環境を整える予定です）

変則将棋AIに興味がある、盛り上げたいという方は、[CONTRIBUTING.md](./CONTRIBUTING.md)もご覧ください。

## Repository Overview

This repository is a Cargo workspace. The crates are intentionally split by
responsibility:

- [`haitaka`](haitaka/README.md): core board representation, SFEN parsing, legal
  move generation, perft examples, and DFPN mate search.
- [`haitaka_types`](haitaka_types/README.md): shared core types such as pieces,
  colors, squares, bitboards, moves, and slider helpers.
- [`haitaka_wasm`](haitaka_wasm/README.md): browser-facing `wasm-bindgen` layer
  exposing search, iterative deepening, perft, DFPN, and NNUE loading.
- [`haitaka_learn`](haitaka_learn/README.md): NNUE data generation, training
  orchestration, export, and verification.
- [`haitaka_cli`](haitaka_cli/README.md): local launch tools for play/debugging,
  engine self-play/rating checks, and Shogitter Engine Package v1 generation.

Supporting docs:

- [CONTRIBUTING.md](CONTRIBUTING.md): how different kinds of contributors can
  help.
- [ROADMAP.md](ROADMAP.md): post-launch direction.
- [docs/benchmarks.md](docs/benchmarks.md): benchmark commands and reporting.
- [docs/models.md](docs/models.md): model registry (the adopted small NNUE per rule).
- [docs/nnue-small-net-results.md](docs/nnue-small-net-results.md): the current,
  successful NNUE training record (small king-free nets, CPU-only). The older
  `docs/nnue-training-anhoku-v0.*` records describe the earlier large-net
  approach and are kept for reference.
- [docs/shogitter-package.md](docs/shogitter-package.md): package layout for
  Shogitter.

## What Works Now

- Standard shogi legal move generation.
- Piece-influence variant support for Annan, Anhoku, Antouzai, Taimen, Haimen, Tenkyo, Kanan, Anki, and the Neko family (Neko, Nekoneko, Yokoneko, Yokonekoneko).
- Perft, legal move generation, DFPN, and NNUE benchmark harnesses.
- DFPN mate search in the core engine.
- Browser-facing WASM search APIs.
- Local play/debug and self-play/rating commands.
- A `.tgz` Shogitter Engine Package v1 generator for `wasm-bindgen` engine
  artifacts.
- Local NNUE data generation, trainer orchestration, export, and verification. (not tested)

## Quick Start

Run the launch-focused workspace tests:

```bash
cargo test --workspace
cargo test --workspace --features annan
```

Run additional variant-specific tests for crates that expose those feature
flags:

```bash
cargo test -p haitaka --features anhoku
cargo test -p haitaka_wasm --features anhoku
cargo test -p haitaka_learn --features anhoku

cargo test -p haitaka --features antouzai
cargo test -p haitaka_wasm --features antouzai
cargo test -p haitaka_learn --features antouzai
```

Ask the engine for one local move:

```bash
cargo run -p haitaka_cli -- play --human none --depth 3
cargo run -p haitaka_cli --features annan -- play --human none --depth 3
```

Compare a learned NNUE against the built-in handcrafted evaluator with a single
`self-play` command:

```bash
cargo run -p haitaka_cli --release -- self-play \
  --games 100 \
  --threads 0 \
  --movetime-ms 100 \
  --a-eval nnue \
  --opening-random-plies 4 \
  --seed 1 \
  --nnue path/to/model.nnue
```

The summary reports an approximate Elo-style difference as `A - B`, so positive
numbers mean the NNUE side outscored the handcrafted side. `--threads 0` uses
all available CPU threads; set an explicit value to cap parallel self-play.
Use movetime for strength checks because fixed-depth matches can hide search
speed improvements. When movetime is set, omitted `--a-depth` and `--b-depth`
mean uncapped iterative deepening.

For external-engine matches, native engine archives, opening suites, and JSON
reports, see [docs/self-play.md](docs/self-play.md).

Run the core examples:

```bash
cargo run -p haitaka --release --example perft -- 4
cargo run -p haitaka --release --example dfpn -- "8k/6G2/7B1/9/9/9/9/9/K8 b R 1"
```

Run benchmark samples:

```bash
cargo bench -p haitaka --bench perft -- --noplot
cargo bench -p haitaka --bench dfpn -- --noplot
cargo bench -p haitaka_wasm --bench nnue -- --noplot
```

For more benchmark coverage, see [docs/benchmarks.md](docs/benchmarks.md).

## Build WASM

You can build WebAssembly and run the engine in the browser. There's also a command for generating a package for Shogitter. 

See [haitaka_wasm/README.md](haitaka_wasm/README.md).

## Feature Flags

### Core and Shared Types

- `std`: standard-library support in shared types.
- `qugiy`: alternative slider move implementation inherited from upstream.
- `annan`: friendly piece behind the mover donates movement.
- `anhoku`: friendly piece in front of the mover donates movement.
- `antouzai`: friendly pieces immediately left and/or right of the mover donate
  movement.
- `taimen`: enemy piece in front of the mover donates movement (mutual swap).
- `haimen`: enemy piece behind the mover donates movement (mutual swap).
- `neko`: vertical run of friendly pieces; partners swap movement by run reflection.
- `nekoneko`: vertical run of any-color pieces; partners swap movement.
- `yokoneko`: horizontal run of friendly pieces; partners swap movement.
- `yokonekoneko`: horizontal run of any-color pieces; partners swap movement.
- `tenkyo`: point-symmetric piece around 5,5 donates movement, regardless of color.
- `tenjiku`: 加南将棋 (Kanan Shogi, ID 56). A friendly piece behind the
  mover adds its movement. The feature keeps the legacy name for compatibility.
- `tenjiku-mate`: 天竺将棋 (Tenjiku Shogi, ID 176). A checked king adds the
  movement of every checking piece, oriented to the king's side.
- `anki`: friendly pieces on chess-knight squares donate movement.
- `oute`: giving check wins immediately.
- `sanmaime`: reaching three total pieces in hand wins immediately.
- `inochinotokin`: making a Tokin wins immediately.
- `tennouzan`: 天王山の玉 (rule 172); moving the physical King to 55 (USI `5e`) also wins immediately.
- `shihonkangen`: reaching five total pieces in hand loses immediately.
- `ningenshogi`: a checkmating player loses until both players have moved all
  their original, uncaptured pieces. Completion by only one player is insufficient.
- `igyoku`: the physical King cannot move.
- `hitomasuou`: the physical King is confined to the six-square home zone.

Donor features are mutually exclusive. Outcome-rule features may be combined;
king-constraint features are mutually exclusive. These three groups are
orthogonal. Category marker features are enabled automatically and are not
user-facing build options.

### `haitaka_wasm`

- `annan`
- `anhoku`
- `antouzai`
- `taimen`
- `haimen`
- `neko`
- `nekoneko`
- `yokoneko`
- `yokonekoneko`
- `tenkyo`
- `tenjiku`
- `tenjiku-mate`
- `anki`

### `haitaka_learn`

- `annan`
- `anhoku`
- `antouzai`
- `taimen`
- `haimen`
- `neko`
- `nekoneko`
- `yokoneko`
- `yokonekoneko`
- `tenkyo`
- `tenjiku`
- `anki`

### `haitaka_cli`

- `annan`
- `anhoku`
- `antouzai`
- `taimen`
- `haimen`
- `neko`
- `nekoneko`
- `yokoneko`
- `yokonekoneko`
- `tenkyo`
- `tenjiku`
- `tenjiku-mate`
- `anki`

Use the same feature flag consistently across crates when working on a variant.

## NNUE Notes

- Standard shogi NNUE uses the same network layout as Fairy-Stockfish `HalfKAv2^`.
- Donor-rule variants use an extra real donor block instead of overloading `^`:
  - standard / handicap: `HalfKAv2^`
  - Annan / Anhoku / Taimen / Haimen / Neko / Nekoneko / Yokoneko / Yokonekoneko / Tenkyo / Kanan: `HalfKAv2^+DonorSingleEff`
  - Antouzai: `HalfKAv2^+DonorPairSlots`
  - Anki: `HalfKAv2^+DonorKnight8Slots`
  - experimental Anhoku Feature V2: `HalfKAv2^+DonorReceiverPairV2` (V1 remains the default until the controlled Phase 11-B experiment)
- `haitaka_wasm` can load external `.nnue` files and search with that evaluator.
  - You can find an example NNUE file for standard Shogi at [Fairy Stockfish's official site](https://fairy-stockfish.github.io/nnue/)
- `haitaka_learn` now supports standard, handicap, Annan, Anhoku, Antouzai, Taimen, Haimen, Tenkyo, Kanan, Anki, and the Neko family (Neko, Nekoneko, Yokoneko, Yokonekoneko) NNUE data generation / train / export / verify flows.
- Variant runs must use the matching feature build:
  - `--features annan`
  - `--features anhoku`
  - `--features antouzai`
  - `--features taimen`
  - `--features haimen`
  - `--features neko`
  - `--features nekoneko`
  - `--features yokoneko`
  - `--features yokonekoneko`
  - `--features tenkyo`
  - `--features tenjiku`
  - `--features anki`
- `haitaka_learn` now emits a concrete `rule_id` for built-in standard, handicap, Annan, Anhoku (`55`), Antouzai (`95`), Taimen (`72`), Haimen (`74`), Neko (`130`), Nekoneko (`131`), Yokoneko (`132`), Yokonekoneko (`133`), Tenkyo (`151`), Kanan (`56`), and Anki (`94`) runs.
- `rules.rule_id` remains as an override when you need to match an external registry or when a custom handicap opening has no preset-based default.

For training details, see:

- [`haitaka_learn/README.md`](haitaka_learn/README.md)
- [`docs/vast-ai-nnue-training.md`](docs/vast-ai-nnue-training.md)
- [`haitaka_learn.toml`](haitaka_learn.toml)

## Acknowledgments

This project still builds on the original `haitaka` design and on ideas/code
structure from `cozy-chess`.

Relevant references:

- [`tofutofu/haitaka`](https://github.com/tofutofu/haitaka)
- [`analog-hors/cozy-chess`](https://github.com/analog-hors/cozy-chess)
- Fairy-Stockfish NNUE tooling and model layout
- [`haitaka-variant-nnue-pytorch`](https://github.com/na2hiro/haitaka-variant-nnue-pytorch)

## License

MIT. See [LICENSE](LICENSE).

### Composable hand rules

Capture, shared/no-use/double/cancelling hands, points, and Suika fusion can be
combined with existing donor and outcome profiles. See
[hand-rule configuration and compatibility](docs/hand-rules.md).
