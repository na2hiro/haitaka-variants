# 通常移動を使う追加ルール

古将棋・５五系のJSON v3基盤を再利用し、次の28ルールを追加した。
持ち駒不使用54は最新mainの `fushiyo` を再利用するため、新しい駒取り処理は実装しない。
将棋ったー側ではこれらに既存の持ち駒系6種を加え、計35ルールをHaitakaに接続する。

| 段階 | ルールID | feature |
| --- | --- | --- |
| 2 | 不成111・二歩あり138 | `narazu`, `nifu-ari` |
| 3 | 小京左京46・右京47・仲人65・クイーン王147 | `sho-kyo-left`, `sho-kyo-right`, `nakodo`, `queen-king` |
| 4 | 取らず銀30・相取らず銀31・ざりかに153・ざりかにとんぼ165 | `torazu-gin`, `ai-torazu-gin`, `zarikani`, `zarikani-tonbo` |
| 5 | 狭い79・せっまい90・広い91 | `semai`, `semmai`, `hiroi` |
| 6 | どうぶつしょうぎ17 | `dobutsu` |
| 7 | 取る一手28 | `toruichi` |
| 8 | 飛車92・角103・精霊棋159・京左京44・右京45 | `hisha`, `kaku`, `seireigi`, `kyo-left`, `kyo-right` |
| 9 | 突撃88 | `totsugeki` |
| 10 | 相八方桂21・八方桂20 | `ai-happokei`, `happokei` |
| 11 | Patrol112・Lortap113 | `patrol`, `lortap` |
| 12 | 獅子王22・奔王vs獅子117 | `shishio`, `hono-shishi` |
| 13 | 二玉163 | `nigyoku` |

## ルール固有の挙動

- 不成は盤上で行き所がなくなる移動も許す。行き所のない駒を打つことは禁止する。
- 二歩ありは筋ごとの歩数制限だけを除き、通常の成り・打ち歩詰めなどの制約を保つ。
- 仲人を打って詰ませる手は合法で、歩だけを対象とする打ち歩詰め制限を適用しない。
- 捕獲制限は合法手だけでなく、王駒への攻撃判定にも適用する。成銀は取らず銀の保護対象にしない。
- 取らず銀は後手から始める。JSON内のsideと盤上のcolorは先後の向きであり、将棋ったーの手番インデックスをそのまま渡さない。
- ざりかに系では幼王は捕獲できず、王手放置を許す。矩形7×6盤を使う。
- どうぶつしょうぎは王手放置・ライオンの捕獲を許し、安全な最奥段へのライオンの移動をトライ勝ちとする。持ち駒・ひよこの成りも再現する。
- 取る一手はcoreの擬似捕獲判定を使う。ピンされた非王駒でも捕獲義務が生じる一方、自玉が王手中なら免除する。王しか取れず、候補がすべて敵に守られている場合も強制しない。

## 構造と再生成

`classical/ordinary.rs` がルールの方針、`ordinary_defs.rs` が生成された駒・配置の定義を持つ。
盤・持ち駒・成り・棋譜・探索は既存のClassicalGameを再利用する。評価はhandcraftedで、9×9 NNUE/SFNNはロードしない。

第1巡の定義は `inputs/definitions.json`、全28種の最新の定義は
`plans/next-rule-groups/inputs/phase2-definitions.json` に固定した。
再生成時は将棋ったー側の `nextRulesDefinitions.test.ts` で定義を出力し、次を実行する。

```sh
python3 scripts/generate-next-rules.py plans/next-rule-groups/inputs/phase2-definitions.json \
  --through 13 --web ../shogitter-3
rustfmt --edition 2024 haitaka/src/extended/classical/ordinary_defs.rs
```

各featureを単独でビルドする。通常のSFEN/USI形式は `fushiyo` のみで、この表の28種はJSON v3のCLI・WASM APIを使う。

```sh
cargo build --release -p haitaka_cli --features dobutsu
cargo run --release -p haitaka_cli --features dobutsu -- json startpos
```

## 検証

新規15ルールの1,113局面・35,167遷移で、coreとnativeの合法手集合・盤面・持ち駒・勝敗が一致した。
同梱WASMも同じ固定／乱数局面をcoreと照合し、時間予算が小さい場合も合法手を返すことを確認した。
持ち駒不使用は80局面でcoreとWASMの合法手数・持ち駒なし・打ち駒なしを確認した。
ブラウザーでは16ルールすべてでモデル準備とAIの応手を確認した。

coreとnativeの照合は将棋ったー側の `ordinaryRulesReference.test.ts`、coreと同梱WASMの照合は
`ordinaryRulesWasm.test.ts`、画面上の対局確認は `haitaka-ordinary.spec.ts` にある。
原本・WASMハッシュ・ビルド元commitは `plans/next-rule-groups/results/verification.json` と同ディレクトリのログに保存した。

第2巡の13種は1,044局面・44,783遷移でnative/WASMとcoreが一致した。
既存の持ち駒系6種も588局面・32,531遷移でWASMとcoreを照合し、19種のブラウザー対局を確認した。
詳細は `plans/next-rule-groups/phase2.md` と `results/phase2/verification.json` を参照。

第2巡では `CHECK`（自玉の王手放置を禁ずる）と `CHECKMATE`（詰みを判定する）を分離した。
獅子は `LION`（複数段移動）と `LION_CAPTURE_RULES`（中将棋固有の捕獲制限）を分離し、
獅子王と奔王vs獅子では後者を無効にする。Patrol/Lortapは捕獲前の盤上の幾何学的な味方の利きを使う。

## 逆将棋・フットワーク・同禁将棋・獅子将棋

4ルールとも `haitaka-json-v3` のネイティブCLIとWasmで使う。探索は既存のビットボード、置換表、手書き評価を共有する。各featureは単独で選択する。

| ルールID | ルール | feature | ルール固有の処理 |
| ---: | --- | --- | --- |
| 175 | 逆将棋 | `gyaku` | 初期配置の駒の所属を反転。自陣3段への出入りで任意成り。行き所のない升への移動・駒打ちも許す |
| 38 | フットワーク | `footwork` | 玉の横・斜めの一歩だけが1筋と9筋をまたぐ。王手放置を許すが詰みで終局する |
| 145 | 同禁将棋 | `doukin` | 直前に移動または打たれた駒を取れるのは、着手後に王手を受けない玉だけ |
| 127 | 獅子将棋 | `shishi` | 取った駒は除去し、相手の玉・太子を取り切ると勝ち。獅子・角鷹・飛鷲の二段移動と獅子取り制限を扱う |

同禁将棋のJSONは `position.state.lastDestination` に直前の移動・駒打ち先を `[筋, 段]` で持つ。棋譜を添える場合は再生した状態と照合する。獅子将棋の二段移動は `path` に中継マスと終点を格納し、継続途中の入力は `pending` に `from` と `via` を指定する。

```sh
cargo build --release -p haitaka_cli --features shishi
target/release/haitaka_cli json startpos | target/release/haitaka_cli json search --depth 4
cargo xtask package --ruleset shishi
cargo test -p haitaka --features additional-rules --lib additional
```

将棋ったー `f7d4584` のcoreに対して432局面・14,450遷移で合法手、着手後の盤面・持ち駒、勝敗が一致した。継続中の局面では手番も照合した。4ルールのCLIとWasmターゲットのビルドを確認し、獅子将棋はNode.js向けWasmで二段移動の列挙と探索・着手適用を実行した。

### 4ルールの探索速度

初回実装を `perf record -e cycles:u` で計測して、王手判定、合法手の整列、獅子の二段移動の駒取り評価を改善した。王手判定は同じ方向の長駒について最初の遮蔽物を共有する。合法手は生成順を使い、探索の優先度順への並べ替えでは指し手バッファを再利用する。

i7-6700の1コアに固定し、各ルールの初期局面と固定乱数で作った24・44・64手目の4局面を、各35万ノードを上限に探索した。前後交互のウォームアップ後、3回の中央値を採用した。すべての局面で最善手、評価値、到達深さ、訪問ノード数が一致した。

| ルール | 初回実装（千NPS） | 改善後（千NPS） | 速度比 | 1ノード当たりCPUサイクル |
| --- | ---: | ---: | ---: | ---: |
| 逆将棋 | 1,240 | 1,435 | 1.16倍 | 14.9%減 |
| フットワーク | 1,521 | 1,766 | 1.16倍 | 14.8%減 |
| 同禁将棋 | 1,143 | 1,375 | 1.20倍 | 16.9%減 |
| 獅子将棋 | 1,359 | 1,639 | 1.21倍 | 16.8%減 |
