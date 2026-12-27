# 性能変化系 Wasm の配布ビルド

Shogitter のルール ID で選べる13ルール分を、非 SIMD と SIMD の Wasm にまとめる。
`tenjiku` は ID 56 の加南将棋、`tenjiku-mate` は ID 176 の天竺将棋。
どちらも L1=256 で、コンパイル時に選択するルール固有の NNUE 形式を使う。
モデルを含む配布マニフェストは Shogitter 側で作る。

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.118
python3 scripts/donor-wasm-bundle/build.py --bundle-only
```

Rust 1.98.1、Python 3.12 以降で検証。入力ソースは `--revision` で指定でき、既定は
現在の HEAD。配布ビルドの依存は `dependencies.lock` に固定する。
`target/donor-wasm-release/runtime.json` に ID、ソースリビジョン、各成果物の相対パス、
展開後のサイズと SHA-256 を出力する。`--out` で出力先、`--isa` で単独 ISA を選べる。
Shogitter へ公開する一式には両 ISA が必要。

生成ワークスペースには各ルールの既存 Rust 実装をそれぞれライブラリとして取り込み、
利きテーブルを一つの crate からリンクする。JS との境界でルールを選び、
各探索内ではそのルールに特殊化した既存のコードを使う。
通常の wasm-bindgen ビルドも既存の Cargo feature で引き続き利用できる。

`DonorEngine(ruleId)` は直接探索、perft、NNUE 読み込み、履歴付き USI を公開する。
天竺将棋（ID 176）では `load_sfnn` で既定の SFNN と SFNN mini も読み込める。
直接探索用の評価器は従来の API と同じく Wasm 内のルール別スロットに保持する。
枝刈りも `set_pruning("recommended")` でルール別に選び、`pruning()` で確認できる（既定は枝刈りなし）。
USI セッションは初回の `send` でその評価器を引き継ぐため、モデルは先に読み込む。
Shogitter の Worker は対局のルールと評価器に対応するスロットを使う。

## 勝利条件系7ルールの試作

`--profile win-condition` で王手、三枚目、いのちのと金、資本還元、人間将棋、
天王山、手数将棋の SIMD・非 SIMD バンドルを生成する。7ルールは9×9の飛車・角の
利きテーブルを共有する。ルールごとの探索と評価器は従来通り個別にコンパイルする。
小型 NNUE は Shogitter の現行設定に合わせ、`sanmaime` は L1=128、
`oute`、`inochinotokin`、`shihonkangen` は L1=256 を使う。
SFNN micro と mini は Shogitter が対応している6ルールからロードできる。

```sh
python3 scripts/donor-wasm-bundle/build.py --profile win-condition --bundle-only
node scripts/donor-wasm-bundle/verify-win-condition.mjs \
  target/win-condition-wasm-release /path/to/standalone /path/to/shogitter
```

比較先には同じリビジョン・ツールチェーンで `haitaka_wasm` を直接ビルドした
`<scalar|simd>/<rule>/haitaka_wasm.js` と `haitaka_wasm_bg.wasm` を置く。
Cargo feature は `win-condition-rules.json` のルール名と `features`。
SIMD と非 SIMD ではそれぞれ `RUSTFLAGS=-Ctarget-feature=+simd128` と
`-Ctarget-feature=-simd128` を使い、`wasm-bindgen --target web` で生成する。
検証スクリプトは Shogitter のモデルで評価・探索と USI の終局処理を照合し、
Wasm と JS の gzip サイズ、同じ探索ノード数での実行時間を JSON に出力する。

## 小盤の配布ビルド

- `small-5x5` は5五将棋と金銀将棋（ID 51、110）。
- `small-5x6` はゴロゴロ将棋とゴロゴロプラス（ID 96、97）。

各プロファイルで SIMD 版と非 SIMD 版を生成する。小盤用の利き生成を使い、
各ルールの探索と L1=128 の NNUE を個別にコンパイルする。

```sh
python3 scripts/donor-wasm-bundle/build.py --profile small-5x5 --bundle-only
python3 scripts/donor-wasm-bundle/build.py --profile small-5x6 --bundle-only
```
