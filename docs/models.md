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
