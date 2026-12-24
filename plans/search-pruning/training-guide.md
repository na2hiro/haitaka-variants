# 枝刈りと学習・検証の手順（学習ワーカー向け）

新しいルールの NNUE を作るとき、または既存ルールを追加学習するときに、探索の枝刈りをどう扱うかの決まり。
背景と測定結果は [json.md](json.md)（JSON 系）と Board 系ブランチの `plans/search-pruning/README.md` にある。

## 要点

1. **教師データの生成は枝刈りなし（`none`）のまま。** 変えるなら A/B で確かめてから。
2. **ネットの選抜（新ネット 対 旧ネット・handcrafted）は、両側を同じ探索設定で測る。** 採用判定は従来どおり `none` で行い、過去の結果と比べられるようにする。
3. **ネットを採用したら、そのネットで「推奨設定 対 `none`」を時間制で 1 回測る。** 有意に悪化していなければ、そのルールを推奨表に入れる（または入れたままにする）。
4. **時間制の対局は、CPU が十分に割り当てられていることを両側の NPS で確かめる。**

## 1. 教師データの生成

- `json nnue-generate` には `--pruning`（既定 `none`）がある。どのワーカーでも、生成の探索は明示的にこの値になる。
  `none` 以外にすると、`config.json` に `"pruning"` が残る。
- これまでの学習済みネットは、すべて `none` のラベルで作った。
  枝刈りを入れると同じノード数でも深く読むので、ラベルが変わる。ラベルの質が上がるかは**測っていない**。
  Board 系の PVS/LMR では、1万ノードではラベルがほとんど良くならなかった。
- 試すなら A/B にする。同じ局面数・同じ学習設定で `--pruning none` と `--pruning recommended` のデータから 2 本学習し、`nnue-match` で比べる。
  良ければ、そのルールの生成手順に書き足す。
- ワーカーの環境に `HAITAKA_JSON_PRUNING`（JSON 系）や `HAITAKA_PRUNING`（Board 系）を**置かない**。
  `nnue-generate` は明示値を使うので影響を受けない。ただし `json search` などは環境変数を初期値にする。
  Board 系の自己対局生成も環境変数を初期値にする（Board 系ブランチの `haitaka_wasm/src/pruning.rs`）。

## 2. ネットの選抜

- `json nnue-match` の `--candidate-pruning` / `--opponent-pruning` は既定が `none`。採用判定はこのまま行う。
  ノード数固定（`--nodes-per-move`）で評価の質を比べる手順もそのまま使える。
- 最終候補は、両側 `recommended` でも 1 回測るとよい。本番（将棋ったーで推奨設定を使うようになった後）の強さに近い。
  ただしノード数固定では、枝刈りによる NPS の低下が見えない。枝刈りの効果を測るときは時間制にする（次節）。

## 3. 枝刈りのスクリーニング（ネット採用後に毎回）

評価のスケールが変わると、枝刈りの効き方が変わる。RFP の余裕幅は「120 × 深さ」で、センチポーン相当の評価を前提にしている。
新しいネットを採用したとき、handcrafted から NNUE に替えたとき、新しいルールを足したときは、次を 1 回測る。

### 手順（古典系 JSON ルール）

```sh
CLI=<そのルールの haitaka_cli（--features <rule>,classical-nnue）>
NET=<採用したネット>
"$CLI" json nnue-match --nnue "$NET" --opponent "$NET" --output runs/<rule>-rec-vs-none \
  --pairs 128 --jobs 4 --move-ms 100 --max-plies 1024 \
  --candidate-pruning recommended --opponent-pruning none
```

- 推奨表にまだ無いルールは `recommended` が `none` になるので、代わりに `--candidate-pruning all,partial` を指定する。
- 中将棋は `json self-match --nnue <minase> --move-ms 200 --pairs 64`。ほかのルールで NNUE が無いときも `json self-match`（handcrafted）を使う。
- 大型将棋は天竺大将棋と大大将棋だけ測った（`json self-match`、handcrafted）。ほかの大型ルールは推奨表に入れていない。
- 天竺大将棋の教師データは、例外として `--pruning qdelta,qrecap`（1万ノード）で作る。`none` では深さ1を読み切れない局面が多い。

### 判定

レポートの `elo` と `elo95Ci`（A = 推奨側から見たペア Elo）で決める。

| 結果 | 対応 |
|---|---|
| 区間の上端 < 0（有意に悪化） | 推奨表に入れない（入っていれば外す）。下の切り分けをして報告する |
| 推定値 < −15 で区間が 0 をまたぐ | `--seed 29` で 128 ペアをもう 1 回。合わせて判断する |
| それ以外 | 推奨表に入れる（入れたまま） |

- 推奨表は `haitaka/src/extended/search.rs` の `RECOMMENDED`。名前はビルドしたルールの `NAME`（feature 名と同じ。例 `nifu-ari`）。四人将棋の個人戦は `RECOMMENDED_SINGLES` に入れる（`all,partial,paranoid` になる）。
  足したら [json.md](json.md) のルール表にも 1 行足す。
- 切り分けは `poskey`、`poskey,order,lmr`、`all`、`all,partial` の順に `none` と比べる。どの技法で悪化するかが分かる。
- 取りが強制されるルール（取る一手将棋など）とトライのあるルールでは、LMR・RFP・NMP は自動で働かない。
  差が出にくいのは想定どおり。
- 1024 手で打ち切られた対局（`capped`）が多いときは `--max-plies` を上げる。打ち切りを引き分けとして数えない。

### Board 系ルール

Board 系ブランチ（`t3/pruning-strength-experiments`、未マージ）の手順で行う。

- 自己対局の `--a-pruning recommended --b-pruning none`（1手 100 ms、256 局）で測る。
- 推奨表は `haitaka_wasm/src/pruning.rs` の `RECOMMENDED_SPEC`。基本の組は `poskey,lmr,nmp,rfp`。
- 判定は上の表と同じ。

## 4. 計測環境

- **mbp:** 使ってよい（2026-12-17、ユーザーの了承）。4 並列の対局を 2 本まで同時に流した。
  ランナーの雛形は `mbp:~/proj/json-pruning-mbp/queue.sh`。バイナリのビルドは `mbp:~/proj/json-pruning-build.sh`。
- **mba:** 重い作業は必ず `~/bin/cpu-lock <名前> <コマンド>` を通す。4 並列まで。
- **ローカル Linux:** エージェントのシェルから起動すると、cgroup の重みが 10 になる。
  ほかの対局サービスが CPU を埋めると NPS が 1/10 になり、時間制の結果が無効になる。
  `systemd-run --user --unit=<名前> --working-directory=<dir> <コマンド>` で起動し、並列数は空きコアに合わせる。
- 時間制の結果は、両側の NPS（レポートの `search.candidate/opponent` の `nodes / elapsedMs`）を必ず見る。
  同じルールの静かなときの値より大きく低ければ、その結果は捨てる。
- NPS が高いマシンほど枝刈りの差が大きく出る（mbp は mba の約 2 倍、ローカル Linux の約 5 倍）。
  採否の判定には十分だが、場所の違う結果どうしの Elo を直接比べない。
