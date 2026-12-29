# Model Registry

## Adopted models (standard NNUE per rule)

These small king-free nets are the standard NNUE for their rules. They are
trained CPU-only by self-play; the training record is
[nnue-small-net-results.md](nnue-small-net-results.md).

All of them use the L1=256 transformer, so engines that load them must be built
with the rule feature plus `nnue-l1-256`, for example
`cargo build -p haitaka_cli --release --features annan,nnue-l1-256`. Each
file's header carries a per-rule feature hash, so a net only loads into the
engine of its own rule.

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move) |
|---|---|---|---|---|---:|---|---:|
| Anhoku | v1.8 | `anhoku-v1.8` | kf-all8 | KingFreeA+DonorSingleEff | 2,014,965 | `c7fcbebc9d87336f0b30fba2777ca84884132e215c2430f1f0b4bab6597f7e27` | +244 (1 s/move, sealed openings) |
| Annan | v1.4 | `annan-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,954 | `eb52ca73d01faf4fa480590e7ca9be00b6e6eba7074e96bbb297bad4e505d404` | +482 |
| Haimen | v1.4 | `haimen-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,955 | `3a854e9dd5e3d425e46b07246df1e2afeffb6494d7245200dbac4f2788dc71d7` | +476 |
| Taimen | v1.4 | `taimen-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,955 | `2f48a54cf6a224e5065f79d89c59d40cfa10488321604a856bae3bf4170359d8` | +454 |
| Antouzai | v1.4 | `antouzai-v1.4` | kf4 | KingFreeA+DonorPairSlots | 2,896,237 | `b23ac1c5453833610eba54a27751957d040d5f0e70a69048c87a731129409966` | +283 |
| Neko | v1.4 | `neko-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,953 | `7e459348583b930016e6e86a6e9dc3ee774c666cce1813891d0c070317f2099e` | +270 |
| Nekoneko | v1.4 | `nekoneko-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,957 | `c17e812982268c81c3ee0d4f94fb9df0c6a05f7efc3056cec5d0a93a4da100f5` | +476 |
| Yokoneko | v1.4 | `yokoneko-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,957 | `590eff3ee18cd26923213890b1e04b1a387231ceab66e7ad3c52be4123915642` | +332 |
| Yokonekoneko | v1.4 | `yokonekoneko-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,961 | `ed1bfba5ce64bf9c03e66d17797443b38a830a6cf344d16c1150fe1842cb7ddb` | +482 |
| Tenkyo | v1.4 | `tenkyo-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,955 | `0a7e052aff8704b4529f1981e8e760f98c5471427317396244ec869fa5eaa931` | +502 |
| Kanan (`tenjiku`) | v1.4 | `tenjiku-v1.4` | kf4 | KingFreeA+DonorSingleEff | 2,014,956 | `e80faf92282bb79694d3a1480e04c0945aecc6c5476b8674e35e6eb73b35a59a` | +446 |
| Anki | v1.4 | `anki-v1.4` | kf4 | KingFreeA+DonorKnight8Slots | 8,183,913 | `846bc5d1c34ae2e5ca340eb53a83d5502bb5cdf2673fb9cda5f675a7c3d7d927` | +245 |

### Small boards

The ordinary-movement small rules use a plain KingFreeA net sized to their board
(no donor block) with an L1=128 transformer, so their engines are built with the
rule feature plus `nnue-l1-128`, for example
`cargo build -p haitaka_cli --release --features minishogi,nnue-l1-128`.
The training record is [nnue-small-board-results.md](nnue-small-board-results.md).

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move) |
|---|---|---|---|---|---:|---|---:|
| Minishogi | v1.4 | `minishogi-v1.4` | kf4 | KingFreeA (5x5), L1=128 | 280,430 | `3fda937ca636e525492a237f7b35d286c44c3453c111298a40eda8eb2e943762` | +105 |
| Judkins | v1.4 | `judkins-v1.4` | kf4 | KingFreeA (6x6), L1=128 | 343,788 | `f292b8201af8c55d1e32cc7076f8002dd06ca0f700d4f82123c28f02d6068e6c` | +108 |
| Gorogoro | v1.5 | `gorogoro-v1.5` | kf5 | KingFreeA (5x6), L1=128 | 309,229 | `c0396bff1c839ca0e53959832fc8363eea1eecaca2371b98d9dfb3d08e9d0034` | +361 |
| Gorogoro Plus | v1.4 | `gorogoro-plus-v1.4` | kf4 | KingFreeA (5x6), L1=128 | 309,234 | `002dea7b14c4af1a9b6bf88c6a1201eebd31882b58a6de1b3f770886482cba87` | +253 |
| Minishogi Kingin | v1.4 | `minishogi-kingin-v1.4` | kf4 | KingFreeA (5x5), L1=128 | 280,437 | `f61e9de35b9bae6b49f7132ba0eb9345de78a00b497b42a6de86a44ab5ea62d4` | +200 |

### 9x9 win-condition rules

These rules move like standard shogi and only end differently, so they use a plain
9x9 KingFreeA net (1,944 rows, no donor block) with an L1=256 transformer. Their
engines are built with the rule feature plus `nnue-l1-256` (`nnue-l1-128` for
Sanmaime), for example
`cargo build -p haitaka_cli --release --features oute,nnue-l1-256`. They are adopted
only where they also beat SFNN (TuyouraOu11 micro), Shogitter's default there. The
training record is [nnue-win-condition-results.md](nnue-win-condition-results.md); the
Elo values are native ones and the browser margin can be smaller. Elo saturates at +798
(99% score), so Shihon Kangen's results are given as win-loss counts.

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move) | vs SFNN micro (100 ms/move) |
|---|---|---|---|---|---:|---|---:|---:|
| Oute | v1.6 | `oute-v1.6` | kf6 | KingFreeA (9x9), L1=256 | 1,133,673 | `c83932db6ad7dfc99031b58fe3cf5279b985d6376c0d3ab60e8b988274018b49` | +314 | +330 |
| Inochi no Tokin | v1.6 | `inochinotokin-v1.6` | kf6 | KingFreeA (9x9), L1=256 | 1,133,682 | `216d4090e55516fd940fc3bb54f00f055515418ccbda2fe601cb7df88fc0bf71` | +502 | +531 |
| Shihon Kangen | v1.10 | `shihonkangen-v1.10` | kf10 | KingFreeA (9x9), L1=256 | 1,133,682 | `07ea525367dcfdbe1e4c7076bb8575c42ec5e104cebce5c4d96d99ae2c20f2e0` | 511-1 (cap) | 508-4 (cap) |
| Sanmaime | v1.5 | `sanmaime-v1.5` | kf5 (L1=128 retrain) | KingFreeA (9x9), L1=128 | 602,989 | `4854f0da89812ef3d2badbfe25cbe3d7bb0d60c08e7ffa6d8733f89d9f5187cb` | +41 | +184 |

### Tenjiku Shogi (selectable, not the default)

Tenjiku Shogi (`tenjiku-mate`, rule 176) uses the same plain 9x9 KingFreeA net with
L1=256 (`--features tenjiku-mate,nnue-l1-256`). Its net beats the handcrafted
evaluation but loses clearly to SFNN micro, so Shogitter keeps SFNN as the default (its own
fine-tune of micro, below) and offers this net as a choice. The training record is
[nnue-tenjiku-mate-results.md](nnue-tenjiku-mate-results.md).

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move) | vs SFNN micro (100 ms/move) |
|---|---|---|---|---|---:|---|---:|---:|
| Tenjiku Shogi | v1.4 | `tenjiku-mate-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,681 | `90b5850312cb4f8d3f2f6b7f572c380f2b6b908047e4015b190eadf51fa82f6e` | +232 | −420 |

### Hand and King-constraint rules

Eight 9x9 rules whose pieces move as in standard shogi but whose captured pieces or
King placement follow special rules. Each uses the same plain 9x9 KingFreeA net with
L1=256 and its rule id hashed in (`--features <rule>,nnue-l1-256`). The net becomes
Shogitter's default where the rule had only the handcrafted evaluation (54, 57) or where
it beats SFNN micro both natively and with SFNN given its browser speed advantage (119,
146). Elsewhere SFNN stays the default and the net is offered as a choice. The training
record is [nnue-hand-king-results.md](nnue-hand-king-results.md).

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move) | vs SFNN micro (native / browser-matched) | Shogitter default |
|---|---|---|---|---|---:|---|---:|---:|---|
| 持ち駒不使用将棋 (`fushiyo`, 54) | v1.4 | `fushiyo-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,676 | `492f1098df034af135070b93f6a5b4a6a2dd000f15994c5bb9ff82f77dd9c51f` | +227 | — | small NNUE |
| みんなの広場 (`share`, 57) | v1.4 | `share-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,674 | `088ccbf59b49762807fb7209d9dbc255a399723e01f097609e4eda86c29ab36b` | +462 | — | small NNUE |
| 居玉将棋 (`igyoku`, 119) | v1.4 | `igyoku-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,675 | `7e6343ba46a4fe09eb8c7736a46b0144ea7d5a174ad4975da8ade253cd326693` | +265 | +158 / +90 (1.73x) | small NNUE |
| 点数将棋 (`tensuu`, 146) | v1.4 | `tensuu-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,675 | `c3499f341030d4310a6d46c3dd92850987343046d9e9e95c98e4bda745c831ff` | +120 | +121 / +86 (2.20x) | small NNUE |
| ババ抜き将棋 (`babanuki`, 143) | v1.4 | `babanuki-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,677 | `0202cc063a190db7e150164352a34ae4ffdaf6daa175e450e52c031809eabd60` | +258 | +69 / −68 (2.46x) | SFNN |
| 仲間割れ将棋 (`nakamaware`, 24) | v1.4 | `nakamaware-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,679 | `04cb17fbf2c321683d91ae6c3e6372f0b05e40026b8d31699893008ff76a4eaf` | +731 | −4 | SFNN |
| ひとます王 (`hitomasuou`, 126) | v1.4 | `hitomasuou-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,679 | `14fb91704b00fb24c305544a862672b70be12aec77f10e366a1965fe701d31c4` | +288 | −124 | SFNN |
| スイカ将棋 (`suika`, 155) | v1.4 | `suika-v1.4` | kf4 | KingFreeA (9x9), L1=256 | 1,133,674 | `6652f22ac26cc514d2fdfff11715c19fc9331d22bbb1829c5a660a328911cca1` | +173 | −171 | SFNN |

### Heian

The three Heian boards (no drops, promotion to Gold) use a plain KingFreeA net sized to
their board, like the small boards, with an L1=128 transformer and the rule id hashed
in (`--features heian-9x9,nnue-l1-128`). Heian has no SFNN, so the net becomes
Shogitter's default. Their engines also judge decided endgames (a bare or nearly bare
King) by material plus a mop-up term instead of the net, which the results below
include. The training record is [nnue-heian-results.md](nnue-heian-results.md).

| Rule | Version | Model | Training run | Feature set | Bytes | SHA-256 | vs handcrafted (100 ms/move, 1,024-ply cap) |
|---|---|---|---|---|---:|---|---:|
| 平安将棋 8×8 (`heian-8x8`, 12) | v1.3 | `heian-8x8-v1.3` | kf3 | KingFreeA (8x8), L1=128 | 505,070 | `25786b6df20ba212762e4929b6b8a09adebd1bd3d05f61b01f3b5d7aba757e49` | +470 |
| 平安将棋 9×8 (`heian-9x8`, 13) | v1.3 | `heian-9x8-v1.3` | kf3 | KingFreeA (9x8), L1=128 | 551,150 | `470dff45df96a59d89492178a7480d64ced327a11f4d05d1a5c50959f4a17566` | +406 |
| 平安将棋 9×9 (`heian-9x9`, 14) | v1.3 | `heian-9x9-v1.3` | kf3 | KingFreeA (9x9), L1=128 | 602,990 | `a3b3c75c2efaf9fa118b2ff96fb35260cfa3f097dd854780861557252a7ca0a7` | +379 |

### JSON-rule engines

Rules played by the JSON engine (classical piece tables) use a classical piece-square net:
one input per piece kind, square and side plus hand counts, sized to the rule's board and
pieces, with an L1=256 transformer (`ClassicalPieceIds1-L1-256`). Engines are built with
the rule feature plus `classical-nnue`, for example
`cargo build -p haitaka_cli --release --features zarikani,classical-nnue`. The header
carries a hash of the rule's feature layout, so a net only loads into its own rule.
These rules had only the handcrafted evaluation before, so the net becomes Shogitter's
default. The training record is [nnue-json-rules-results.md](nnue-json-rules-results.md).
Shoshogi now runs on the same engine (its Shogitter API stays JSON v1). The nets for the
ancient Heian-dai, Torishogi, Washogi and Dai Shogi stop at the second generation. Dai
Shogi starts with 130 pieces, so its training rows hold 130 feature slots instead of 96
(`ROW_CAPACITY`) and its net is the largest (13.5 MB). Rules without drops (Shoshogi,
Washogi, Heian-dai, Dai Shogi) judge decided endgames with a mop-up score for both
evaluators; Kaku opts out because its colour-bound bishops make a piece lead indecisive.

Tenjiku Dai, Dai Dai, Maka Dai Dai, Tai and Taikyoku Shogi run on the large JSON engine and
share the same feature layout and tools. They have 33,792, 49,130, 55,594, 59,400 and 60,040
inputs, so their transformer is half as wide (`ClassicalPieceIds1-L1-128`; `json nnue-layout` reports
the width as `l1`) and their training rows hold 156, 192, 192, 354 and 804 slots. The 22
promoted golds of Maka Dai Dai Shogi, which differ only in the piece they came from, share
their inputs. Tai Shogi shares its promoted golds the same way and keeps 9 file zones
instead of 25 files, because its full layout would not fit in the 16-bit training rows.
Taikyoku Shogi shares the inputs of pieces that differ only in name and groups its squares
into 5 file zones, mirrored left and right, by 19 rank zones. Its net learned from game
results with `scripts/taikyoku_net_train.py`; the others learned from search scores.
Their matches use the recommended pruning on both sides and a 2,048-ply cap (3,000 for
Tai Shogi, 1,500 at 500 ms per move for Taikyoku Shogi). They have no mop-up score.

| Rule | Version | Model | Training run | Bytes | SHA-256 | vs handcrafted (100 ms/move, 1,024-ply cap) |
|---|---|---|---|---:|---|---:|
| 平安大将棋 (`heian-dai`, 15) | v1.2 | `heian-dai-v1.2` | kf2 | 4,489,053 | `ff57122998187fa0d110dba8e4cf22aea181bb421cc3f13caae5b8cd719fc58a` | +248 |
| 禽将棋 (`torishogi`, 16) | v1.2 | `torishogi-v1.2` | kf2 | 590,749 | `9f6e22c75f37fd7007e1f99880af8988b3c5b7ea0988a71372fc20ededf2644c` | +280 |
| どうぶつしょうぎ (`dobutsu`, 17) | v1.3 | `dobutsu-v1.3` | kf3 | 147,931 | `be69f8db94dc5a854590868f0fb00d27ba6d6461d0c274c9c79c23d37520ea99` | +31 |
| 京都銀閣将棋 (`kyoto`, 19) | v1.3 | `kyoto-v1.3` | kf3 | 338,329 | `1c2be2add7ff91694b91fca94d3c629d2c36d59bf1180dd47f62a10e33333a86` | +149 |
| 相八方桂 (`ai-happokei`, 21) | v1.4 | `ai-happokei-v1.4` | kf4 | 1,351,263 | `33aedb61a6888a7af629788bbef012a826721af25c06249bc2da3d8faacb8e7b` | +349 |
| 取る一手将棋 (`toruichi`, 28) | v1.3 | `toruichi-v1.3` | kf3 | 1,351,260 | `ecf1d63b66aa6782a511a6be9d8b7ef2aec4dd0ffd755f88eb560e8b7c2ee38c` | +93 |
| 取らず銀 (`torazu-gin`, 30) | v1.3 | `torazu-gin-v1.3` | kf3 | 1,520,990 | `b8865e52f4d47cd99fe6fe938c0d7c7c24153eb88af1801792e6c6f756e43aee` | +358 |
| 相取らず銀 (`ai-torazu-gin`, 31) | v1.4 | `ai-torazu-gin-v1.4` | kf4 | 1,351,265 | `93cc152660608f79a1362979a5ea04915fb7a7dc0d2329a77e2a7bcd7fce6184` | +552 |
| 小将棋 (`shoshogi`, 43) | v1.3 | `shoshogi-v1.3` | kf3 | 1,486,172 | `c579bb931430ebb1b0ca81d1ba31cc929a56baf818e9ff3b89cfc1bd53ec0967` | +280 |
| 京将棋(左京配置) (`kyo-left`, 44) | v1.3 | `kyo-left-v1.3` | kf3 | 2,082,396 | `69fc789578a379f245f350d940d5a4b32eff71cfb51ba60a0fbe43b7e5637df1` | +249 |
| 京将棋(右京配置) (`kyo-right`, 45) | v1.3 | `kyo-right-v1.3` | kf3 | 2,082,397 | `853a0525c4e27e36cbbbba38af4ec6131ff11710587077a07ece7516729ed8fe` | +212 |
| 小京将棋(左京配置) (`sho-kyo-left`, 46) | v1.3 | `sho-kyo-left-v1.3` | kf3 | 1,527,520 | `ceb2669198a91582bc7f0bd51ab84b9748cca62f990cc720adf4e4164a7f6ffb` | +304 |
| 小京将棋(右京配置) (`sho-kyo-right`, 47) | v1.3 | `sho-kyo-right-v1.3` | kf3 | 1,527,521 | `5c5d0afa114df7b2a55c3ac4e14220b7456fbdf3f80443580774966112fb7bfc` | +256 |
| 大将棋 (`daishogi`, 49) | v1.2 | `daishogi-v1.2` | kf2 | 13,540,124 | `ce7cdae91c3f3bdd54316edafd4a8a7caf788888631339b77d25546d2f32aea3` | +199 |
| 和将棋 (`washogi`, 50) | v1.2 | `washogi-v1.2` | kf2 | 4,157,211 | `6c4dc31a1021a03243f259c0c16ee963a67fb6ac06d926de84ef3833b6174d0a` | +211 |
| 天竺大将棋 (`tenjiku-dai`, 59) | v1.2 | `tenjiku-dai-v1.2` | kf2 | 9,775,199 | `9da5198bdba0cfda824add70e6ba74c962ababc509c72fbdb7dce6b58098affb` | +198 (2,048-ply cap) |
| 大大将棋 (`dai-dai`, 60) | v1.2 | `dai-dai-v1.2` | kf2c | 14,192,540 | `229f71eb6c58025801c3707ce7e8930cedf98a908e03963ab60e5e14fcc2c5a0` | +320 (2,048-ply cap) |
| 摩訶大大将棋 (`maka-dai-dai`, 61) | v1.2 | `maka-dai-dai-v1.2` | kf2 | 16,054,176 | `bd466ff97bfb979d712e282e4ac31b7f68017764a70aadd11b36f8746539eda1` | +221 (2,048-ply cap) |
| 泰将棋 (`taishogi`, 63) | v1.3 | `taishogi-v1.3` | kf3a | 17,150,301 | `7c9e28bf8dd8fb1aa9f7d821f58a02eb2326822795ed48c1b1c7c3b23303553e` | +379 (3,000-ply cap) |
| 大局将棋 (`taikyoku`, 64) | v1.2 | `taikyoku-v1.2` | w64 | 17,334,620 | `3fef270e190cb3ddee7dd6a7b7999bcb08ca6ccaa91aef37a647189640692e62` | +417 (500 ms/move, 1,500-ply cap) |
| 仲人将棋 (`nakodo`, 65) | v1.3 | `nakodo-v1.3` | kf3 | 1,351,258 | `5c6ef235278193ea0ab234065192e2156a36b114f0c855c47f5017f2a3515316` | +341 |
| 狭い将棋 (`semai`, 79) | v1.3 | `semai-v1.3` | kf3 | 1,077,081 | `06f42b1017ee56bc2cd7b1742711007c99e47c7872595ddf424ce24e0644e2be` | +271 |
| 突撃将棋 (`totsugeki`, 88) | v1.3 | `totsugeki-v1.3` | kf3 | 1,351,261 | `b991687adf5bb7bbb7ac7ebe566185e787f3c14215e6e6a89cc3330fb66a235f` | +215 |
| せっまい将棋 (`semmai`, 90) | v1.3 | `semmai-v1.3` | kf3 | 855,130 | `f63dca455e452bf30f31ed9a6730746062941c2b8bb09fd18cc4869ada84c11a` | +298 |
| 広い将棋 (`hiroi`, 91) | v1.3 | `hiroi-v1.3` | kf3 | 1,969,241 | `39ff3573bdc6d7f586346b9334d5af43356e2d8f37231198372f168943388a98` | +198 |
| 飛車将棋 (`hisha`, 92) | v1.3 | `hisha-v1.3` | kf3 | 381,849 | `a3d1aa5d092fb4779dc0e44ef291b8a309c968c4ec787c584399b5e17b20cb5d` | +344 |
| マイクロ将棋 (`microshogi`, 98) | v1.3 | `microshogi-v1.3` | kf3 | 289,374 | `f9633d1520a5743b04a63d26e350eef50ce13498d96f51bec6e824937cacfad5` | +98 |
| 角将棋 (`kaku`, 103) | v1.3 | `kaku-v1.3` | kf3 | 252,376 | `47802c79e5de9931ba985b14c15ff9eb4d9441402ef47ac0929df78743cfec86` | +140 |
| 不成将棋 (`narazu`, 111) | v1.4 | `narazu-v1.4` | kf4 | 822,497 | `b18de43b4060b443be9b58209ae452143b3988d061ff204cb47f353b94d154e8` | +354 |
| Patrol将棋 (`patrol`, 112) | v1.3 | `patrol-v1.3` | kf3 | 1,351,258 | `49e7980e432634043d09725b729de4081bb69293874791b53be3e5891163c10e` | +429 |
| Lortap将棋 (`lortap`, 113) | v1.3 | `lortap-v1.3` | kf3 | 1,351,258 | `7a6ead443c63639825b9ea8a44ee373ed51cf9c7d9785857a23a2f3c10dedbe5` | +209 |
| 奔王vs獅子 (`hono-shishi`, 117) | v1.4 | `hono-shishi-v1.4` | kf4 | 1,529,695 | `6fd5d2e874589c6cfa4d702b122d89c1234653bed95d96829b146a04cd8c2520` | +482 |
| 金桂舞将棋 (`kinkei-mai`, 123) | v1.3 | `kinkei-mai-v1.3` | kf3 | 175,134 | `81934edf11dd42a8a7d3cd81d7d7a8fc8929ef1cc591124d95c8f16e83698e30` | +122 |
| 京都将棋vs５五将棋 (`kyoto-minishogi`, 125) | v1.3 | `kyoto-minishogi-v1.3` | kf3 | 579,875 | `41aa6d9501d6f185129fffb829bce10e4741f6f3c4e148591b00551aa96bc1e6` | +72 |
| 二歩あり将棋 (`nifu-ari`, 138) | v1.4 | `nifu-ari-v1.4` | kf4 | 1,351,260 | `7817142e0699c4212040ade008e104a4056f2d284d8fa1f9dec3c0bb2452f7fb` | +344 |
| クイーン王 (`queen-king`, 147) | v1.4 | `queen-king-v1.4` | kf4 | 1,351,269 | `74fa0b545c3f7f99b9d0c77d3c0feb7c3b1975b1fd697f511c9a9760f926548c` | +273 |
| ざりかに将棋 (`zarikani`, 153) | v1.4 | `zarikani-v1.4` | kf4 | 226,268 | `4a9a6fc797aa2f7813564fcec1655aa2e9a9356a7d6b64f31eeade170e2189dd` | +219 |
| 精霊棋 (`seireigi`, 159) | v1.3 | `seireigi-v1.3` | kf3 | 1,439,388 | `8e17397a797d9e62b66d68168d6101a56b9cd9e6eca449bbee50bdc839f807d8` | +326 |
| 二玉将棋 (`nigyoku`, 163) | v1.3 | `nigyoku-v1.3` | kf3 | 1,349,083 | `b014ffed64b64d824b200b8b5da2c85e50a2864188ec76d9d439f5e1eebfa25f` | +306 |
| ざりかにとんぼ (`zarikani-tonbo`, 165) | v1.4 | `zarikani-tonbo-v1.4` | kf4 | 271,970 | `cbfd95c7cd7f003da3d952cbe1ef394b6be400b4ed5c414b739d9c4cdfd46398` | +273 |

### Fine-tuned SFNN micro (the default for six rules)

Where no small NNUE beats SFNN (TuyouraOu11 micro), Shogitter uses SFNN. For these six
rules it now uses micro fine-tuned on the rule's own self-play instead of the
standard-shogi original. The nets keep micro's shape and file format
(`SFNN_ka2_2048_8_64_progress8`, the unchanged `progress.bin`), so they load into
the same SFNN engines and run at the same speed. The version is
`v1.<generation>`, as for the small nets. The training record is
[sfnn-finetune-results.md](sfnn-finetune-results.md), and the scripts are
`scripts/sfnn_finetune_generate.sh` and `scripts/sfnn_finetune.py`.

| Rule | Version | Model | Training run | Bytes | SHA-256 | vs SFNN micro (100 ms/move) | vs small NNUE v1.4 | vs handcrafted |
|---|---|---|---|---:|---|---:|---:|---:|
| Tenjiku Shogi (`tenjiku-mate`) | v1.2 | `tenjiku-mate-sfnn-v1.2` | g2 step 6144 | 3,864,625 | `67f571005594d658be90d344052250d58b1a803d049ebb4d6e158df834e2139c` | +95 | 496-16 | 504-8 |
| Tennouzan (`tennouzan`) | v1.2 | `tennouzan-sfnn-v1.2` | t2 step 3072 | 3,864,605 | `d4058d00ef5e70145d6e4d3c0f0002541f8ef99b491336d2d2c5f01c34d9bc10` | +53 | +402 | 498-14 |
| Hitomasuou (`hitomasuou`) | v1.1 | `hitomasuou-sfnn-v1.1` | hm1 step 1024 | 3,864,613 | `655178235140a62d88ddccb07b5b3b349274abdde0fcc4f642d47c4d7594815a` | +110 | +223 | 494-18 |
| Babanuki (`babanuki`) | v1.1 | `babanuki-sfnn-v1.1` | bb1 step 1024 | 3,864,600 | `2a501bf5d7e42be1ebc52bc0abea105df890ae4bd4a5f0ea2b3b14b37d41bc86` | +204 | +77 | +158 |
| Nakamaware (`nakamaware`) | v1.1 | `nakamaware-sfnn-v1.1` | nk1 step 1024 | 3,864,597 | `ea981f94c8c96975e0a656eb9d301335f1f2fc7d9d0e6e938628f377a018b992` | +169 | +195 | 493-19 |
| Suika (`suika`) | v1.1 | `suika-sfnn-v1.1` | sk1 step 1024 | 3,864,602 | `6986862b391660e4e112beca8a6799cc4924d7e8a331789cee055f7db7bc7767` | +135 | +280 | +320 |

Win-loss counts are given where the score is above 95%. The nets are served by
Shogitter as `/engines/haitaka/sfnn-ft/<rule>/<model>-<sha256 prefix>/nn.bin`, next
to a `provenance.json`. License: MIT, as for TuyouraOu11 micro.

### Versions

Each adopted net has a version `v<format>.<generation>[.<retrain>]`, shown in
Shogitter as "Haitaka NNUE v1.4" and carried in the model id (`annan-v1.4`).

- **format**: the network's shape, counted per rule. `1` is KingFreeA+Donor
  with L1=256 and 8 layer stacks for the donor rules, and KingFreeA with
  L1=128 and 8 layer stacks for the small boards and Heian, and KingFreeA with L1=256 and
  8 layer stacks for the 9x9 win-condition rules (L1=128 for Sanmaime). It goes up only when the engine build must change (new input
  features or layer sizes), so nets with the same format load into the same
  engine build of their rule.
- **generation**: the self-play generation the net was trained through (the
  training run `kf4` is generation 4). It goes up each time the training data
  is regenerated with the previous net as the teacher.
- **retrain** (optional): a retrain on the same data, for example with other
  settings or a fix, as in `v1.4.1`.

Anhoku's adopted net was trained on eight generations of data (`kf-all8`), so it
is v1.8.

The weights are not committed to this repository. They are served by
[Shogitter](https://shogitter.com) as `/engines/haitaka/<rule>/<model>-<sha256 prefix>/nnue.bin` (for example `annan-v1.4-eb52ca73d01f`),
next to a `provenance.json` that records the training data and the evaluation.
License: MIT, as for the rest of this repository.

Earlier large HalfKAv2-family nets (`docs/nnue-training-anhoku-v0.*`) are not
adopted; they only edged out the handcrafted evaluation.

## Sharing a model

For a receipt-gated workflow that trains, exports, checks native/WASM parity,
and evaluates a candidate before independent confirmation, see
[Strength-first NNUE workflow](nnue-strength-first-workflow.md).

When you've built a model, please reach out to me on [the official Discord server](https://discord.com/invite/CYRWPQMGXu), create an issue or any other way!

When sharing a model, I'd like to know:

- variant name
- NNUE architecture (in case you changed training code)
- training config
- dataset size
- hardware
- training duration
- validation result
- `haitaka_learn verify` output
- license (MIT is assumed, unless specified)
- download location (do not commit to the repository!)
