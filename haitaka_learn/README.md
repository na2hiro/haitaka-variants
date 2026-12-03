# haitaka_learn

## R0 stage separation

New execution uses strict, stage-specific TOML schemas. `generate-data`,
`merge-data`, `trajectory-audit`, `calibrate-labels`, and `validate-openings`
accept only a combined generation config such as
`haitaka_learn.anhoku-reboot-r0.generation.toml`. It declares trajectory and
label evaluators independently and cannot represent training initialization.
Unknown or legacy cross-stage fields are errors.

`train`, `prepare-bootstrap`, and `export` accept only a training config such as
`haitaka_learn.anhoku-reboot-r0.training.example.toml`. Training consumes
explicit dataset-manifest locators and hashes and declares
`training.initial_checkpoint` as scratch, full precision, or a marked
quantized-import diagnostic. The `pipeline` command requires separate
`--generation-config` and `--training-config` files.

As of R2, `train` is always a fresh command and refuses an output directory
containing a valid checkpoint. Continuing an output requires the explicit
`resume-train --config ...` command. Training-config defaults also disable
resume and random record skipping.

Successful generation and training/export commands publish stage manifests in
the run's `artifacts/` directory. `r0-gate` validates the experiment registry,
historical claim quarantine, frozen artifacts, and production execution spec:

```console
cargo run -p haitaka_learn --features anhoku -- r0-gate \
  --bundle r0/anhoku-reboot
```

Historical all-purpose TOMLs remain audit inputs only; execution commands do
not guess how `paths.bootstrap_nnue` was intended.

Strict generation and merge also fail closed on identity mismatches. The
legacy `--ignore-identity-mismatch` escape hatch is rejected; mismatched shards
must be regenerated from the registered config and code identity.

## R1 correctness gates

`r1a-gate` materializes the fixed 10,240-position board/feature/sign corpus.
`r1b-gate` consumes that passing corpus, generates a deterministic
full-precision PyTorch sentinel checkpoint, repeats its export, independently
emulates the serialized integer graph in Python, and compares every activation
with Rust full-refresh and incremental inference:

```console
cargo build --release -p haitaka_learn --features anhoku
target/release/haitaka_learn r1a-gate \
  --config haitaka_learn.anhoku-reboot-r1a.training.toml \
  --output-dir out/anhoku-reboot-r1a
target/release/haitaka_learn r1b-gate \
  --r1a-dir out/anhoku-reboot-r1a \
  --output-dir out/anhoku-reboot-r1b \
  --limits r0/anhoku-reboot/r1b-quantization-limits.json \
  --python ../engine/variant-nnue-pytorch/.venv/bin/python
```

The R1-B report includes absolute full-precision-to-quantized score and loss
degradation by deterministic split and reference-score bucket. The limits are
frozen in source and the gate fails on any integer score/activation mismatch,
incremental mismatch, repeat-export byte difference, serializer weight clamp,
or accumulator overflow. These are CPU-only correctness gates; they do not
train a model or authorize a strength claim.

## R2 deterministic trainer gate

`r2-gate` runs all CPU-valid deterministic loader/trainer checks and stops
before CUDA. It builds the production C++ loader in a disposable context from
the pinned trainer commit, runs same-seed and explicit-resume debug training,
checks finite validation and partial-batch accounting, and writes a
self-contained Vast.ai bundle:

```console
cargo build -p haitaka_learn --features anhoku
target/debug/haitaka_learn r2-gate
```

The successful pre-GPU report is
`out/anhoku-reboot-r2/r2-pre-gpu-gate-report.json`. Its `passed` field remains
false until the bundle's CUDA gate runs. Upload
`out/anhoku-reboot-r2/anhoku-r2-vast-bundle.tgz`; on a CUDA PyTorch host:

```console
tar -xzf anhoku-r2-vast-bundle.tgz
cd vast-bundle
python3 -m pip install -r r2-gpu-requirements.txt
bash run-r2-gpu.sh
```

The CUDA gate requires the CPU batch schedule exactly and checks every
prediction and declared metric against the frozen cross-hardware tolerance.

## R3 teacher and target calibration

`r3-gate` consumes the hash-frozen R1-A corpus and the passing R2 CUDA report,
then opens a 48-board stratified teacher probe exactly once. It compares
geometric handcrafted budgets to a five-times-deeper independent handcrafted
reference, records C/16 only as a diagnostic control, compares root/leaf/mate
target semantics, audits the inherited score transform, and publishes the R4
label-cost forecast:

```console
cargo build --release -p haitaka_learn --features anhoku
target/release/haitaka_learn r3-gate
```

The command refuses a non-empty `out/anhoku-reboot-r3` so the one-shot decision
block cannot be silently reopened. It generates no production corpus and plays
no strength games.

Rules may add orthogonal win conditions and one King movement constraint while
retaining the existing `ruleset` field for standard, handicap, or donor rules:

```toml
[rules]
ruleset = "annan"
win_conditions = ["oute", "sanmaime"]
movement_constraint = "igyoku"
rule_id = 123
```

`rule_id` is mandatory whenever a win condition or movement constraint is
present. The configured axes must exactly match the Cargo features used to
build `haitaka_learn`.

Supported `win_conditions` values are `oute`, `sanmaime`, `inochinotokin`,
`shihonkangen`, `ningenshogi`, and `tennouzan`. For 天王山の玉 (rule 172),
use `ruleset = "standard"`, `win_conditions = ["tennouzan"]`, and `rule_id = 172`,
and build with `--features tennouzan`. Reaching 55 (USI `5e`) with the physical
King is an additional win; ordinary checkmate and King safety still apply.
Human Shogi reverses checkmate until both players have moved every surviving
original piece; completion by only one player does not permit checkmating.
Rollout boards carry this two-player unmoved-piece history through search and self-play; when an `opening_sfen` is
loaded, all pieces present in that opening are initially considered unmoved.
These outcome rules do not change NNUE input geometry.

`haitaka_learn` is the local CLI/orchestrator for:

- generating Haitaka-native NNUE training data
- invoking the modified `haitaka-variant-nnue-pytorch` trainer
- exporting a `.nnue`
- verifying that the exported net loads and searches inside Haitaka

It keeps Haitaka's inference side compatible with Fairy-Stockfish-style `HalfKAv2^` networks while letting us generate training data for:

- standard shogi
- handicap shogi on the standard 9x9 geometry
- Annan shogi
- Anhoku shogi
- Antouzai shogi
- Taimen shogi (enemy-donor, in front)
- Haimen shogi (enemy-donor, behind)

Ruleset-to-feature-set mapping:

- standard / handicap: `HalfKAv2^`
- Annan / Anhoku / Taimen / Haimen: `HalfKAv2^+DonorSingleEff`
- experimental Anhoku Feature V2: `HalfKAv2^+DonorReceiverPairV2`
- Antouzai: `HalfKAv2^+DonorPairSlots`

## What Is Already Prepared

The example config expects the modified trainer checkout at:

`../haitaka-variant-nnue-pytorch`

The example config at [/haitaka_learn.toml](../haitaka_learn.toml) already points there.

Trainer operations use fresh, pinned build contexts. Dataset-consuming commands
(`train`, `train-select`, `evaluate-checkpoint`, R1-A, and R2) require
`training.build_data_loader = true` so the loader is built in that context.
Bootstrap preparation, checkpoint export, and Phase 11-C checkpoint inspection
use source-only contexts and skip the C++ loader build.

Important environment note:

- `haitaka-variant-nnue-pytorch` is a CUDA-first trainer.
- On macOS / Apple Silicon, the trainer `requirements.txt` is not the happy path because it installs CUDA wheels and `train.py` currently calls `.cuda()` directly.
- This means the current machine is good for data generation and verification, but actual training should happen on a Linux machine with a CUDA-capable GPU.

## Directory Layout

Typical outputs go under the configured `output_dir`, by default:

`./out`

Generated artifacts:

- `datasets/train.bin`
- `datasets/train.json`
- `datasets/validation.bin`
- `datasets/validation.json`
- `artifacts/bootstrap.pt`
- `artifacts/haitaka.nnue`
- `artifacts/export.json`
- `artifacts/verify.json`
- `logs/` for Lightning checkpoints and TensorBoard logs

## Prerequisites

### For data generation and verification

- Rust toolchain that can build the Haitaka workspace

### For training and export

- Python 3.9+
- `cmake`
- C++17 compiler
- NVIDIA GPU with CUDA support
- modified trainer checkout:
  - `../haitaka-variant-nnue-pytorch`

Recommended CUDA-machine setup inside the trainer checkout:

```bash
scripts/install_trainer_requirements.sh ../haitaka-variant-nnue-pytorch
```

The installer creates the trainer virtualenv, upgrades `pip`, and chooses the
requirements file for the detected CUDA runtime. Set
`HAITAKA_TRAINER_REQUIREMENTS=requirements-CUDA128.txt` only when you need to
force a specific requirements file.

## Config

Start from:

[haitaka_learn.toml](../haitaka_learn.toml)

Key fields:

- `[rules]`
  - `ruleset = "standard" | "handicap" | "annan" | "anhoku" | "antouzai" | "taimen" | "haimen" | "tenkyo" | "tenjiku" | "anki"`
  - `tenjiku` is the legacy identifier for Kanan Shogi (加南将棋, ID 56).
  - `handicap = "two-piece" | "four-piece" | "six-piece"` when `ruleset = "handicap"`
  - `rule_id` defaults to the built-in registry for standard, handicap presets, Annan, Anhoku (`55`), Antouzai (`95`), Taimen (`72`), Haimen (`74`), Tenkyo (`151`), Kanan (`56`), and Anki (`94`)
  - set `rule_id` explicitly when using a custom handicap `opening_sfen` without a named preset, or when matching an external registry
  - `opening_sfen` can override the default opening for any ruleset
- `[paths]`
  - `trainer_checkout`
  - `bootstrap_nnue`; when present, `generate-data` requires the file to be
    readable and loadable and uses it as the teacher. Omit the field to use the
    handcrafted teacher.
  - `output_dir`
- `[data]`
  - self-play and sampling parameters
  - `opening_policy = "suite"` loads the tab-separated file in `opening_suite` and
    selects one stable opening ID deterministically per game pair
  - `opening_suite_id` is the human-readable suite version; the raw file SHA-256 is
    computed and stored separately in manifests
  - `opening_policy = "uniform-random"` preserves the old random-opening behavior for
    compatibility and smoke tests; production Anhoku v0.6 does not use it
  - `sampling_policy = "per-game-random-v1"` deterministically chooses a phase per
    game and starts at or after `max(sample_start_ply, opening_random_plies)`; this is
    the default
  - `sampling_policy = "fixed-phase-legacy"` is the explicit compatibility mode for
    reproducing old datasets and may sample during the random opening
  - choose exactly one label-search budget for new configs:
    `search_depth` for legacy fixed-depth labels, or `label_search_nodes` plus
    `label_search_max_depth` for deterministic iterative-deepening labels
  - fixed-node labels count both alpha-beta entries and qsearch entries under
    `node_counting_version = "alpha-beta-plus-qsearch-v1"`; the shared budget
    has zero overshoot, and the manifest reports the two counters separately
  - `incomplete_label_policy = "error"` is the default when a fixed-node
    search cannot complete depth 1; production fixed-node experiments may use
    `"reject-position"` with a versioned rollout policy to skip and explicitly
    count those candidates without changing the self-play trajectory
  - `position_policy = "root-position"` preserves legacy records and is the
    default; `position_policy = "qsearch-pv-leaf"` stores the final traced PV
    leaf with its static evaluation while retaining the root game ply in the
    72-byte record
  - `max_candidate_roots_per_game` caps attempted sampled roots rather than
    accepted records. Phase 8 uses `64` so terminal, mate, and incomplete leaf
    rejection cannot request replacement roots
  - `rollout_search_depth` chooses self-play moves after `opening_random_plies`; keep this
    shallow, for example `1`, when running expensive label depths
  - `self_play_move_policy = "searched-stochastic-rollout-v1"` scores a bounded,
    canonically ordered legal-move set with cheap search, always includes the
    canonical root search's best move, samples within the configured score
    margin, and derives the choice from the pair-index/ply stream. Manifests
    report total legal moves and candidates truncated by the bound.
    `uniform-rollout-v1` remains readable only for historical data; the explicit
    `label-on-sample-legacy` policy reproduces older biased data.
  - `rollout_candidate_limit`, `rollout_score_margin`, `rollout_temperature`,
    and `rollout_rng_version` are part of the generation-semantic identity.
    The current implementation accepts only
    `rollout_rng_version = "splitmix64-v1"`; unknown names are configuration
    errors.
    `opening_random_plies` must be zero for searched-stochastic production.
  - `minimum_train_boards` gates generation, merge, and training using distinct
    packed board payloads (`bin` bytes `0..64`), not accepted-record count.
  - `jobs = 0` uses all available CPU cores; this is the default and the recommended setting for serious generation runs unless memory or thermals force a lower value
  - `shard_games` controls resumable shard size
  - `progress_every_percent` controls stdout progress and ETA frequency
  - `resume = true` reuses completed shard files after interruptions. Each shard records the
    git revision, config-file hash, label budget type/nodes/depth cap/node-counting
    version, position/trace policy, sampling/self-play policy, and teacher-move
    contract; if a resumed
    shard's identity differs from the current run (e.g. a local patch that doesn't affect
    data generation, or a comment-only config edit), `generate-data` reports how much is affected
    and prompts: abort, resume reusing the mismatched shards, or discard and regenerate them.
    Strict R0 generation rejects `--ignore-identity-mismatch`; regenerate the
    mismatched shards instead.
    Throughput (`speed`) and `eta` are computed from freshly generated games only, so restored
    shards no longer distort them.
- `[training]`
  - `features` defaults to the recommended family for the selected ruleset
  - standard / handicap keep `HalfKAv2^`
  - Annan / Anhoku / Taimen / Haimen / Tenkyo / Kanan use `HalfKAv2^+DonorSingleEff`
  - Antouzai uses `HalfKAv2^+DonorPairSlots`
  - Anki uses `HalfKAv2^+DonorKnight8Slots`
  - trainer args like batch size and epoch count
  - `teacher_move_consumers` must remain `false` while the 72-byte record ABI records
    `teacher_move_encoding = "unavailable"`; the overlaid loader does not apply smart
    capture/FEN filtering based on that field
- `[export]`
  - output name and description string
- `[selection]`
  - live checkpoint polling and self-play promotion settings for `cargo train`
  - `batch_games` and `max_games` bound each candidate-vs-incumbent SPRT match
  - `sprt_elo0`, `sprt_elo1`, `sprt_alpha`, and `sprt_beta` control the promotion gate
  - `storage_saver = true` deletes rejected or dethroned checkpoint files only after
    they are no longer the selected model, current incumbent, or newest resume checkpoint
- `[verify]`
  - smoke-search settings

## Standard And Handicap Workflow

Use the default build for standard shogi and handicap shogi.

### 1. Generate data

```bash
cd haitaka-variants
cargo generate haitaka_learn.toml
```

This:

- reads `[rules].ruleset` from the config and runs `haitaka_learn` with the
  matching Cargo feature when one is required
- always uses the release build for data generation
- plays Haitaka self-play games
- samples positions
- labels sampled positions with either the depth budget in `data.search_depth`
  or the fixed-node budget in `data.label_search_nodes`; node-budgeted search
  retains the last fully completed iterative-deepening result
- optionally replaces each sampled root with its deterministic qsearch-PV leaf,
  rejects terminal and mate-saturated examples, and orients the final game
  result to the leaf side to move
  - uses the versioned searched-stochastic rollout for every move under the
    Phase 8D policy, independently of whether the position is sampled
- writes resumable shard files, then assembles trainer-compatible `.bin` files
  plus JSON manifests

Phase 8D-A trajectory and label calibration telemetry:

```bash
cargo run --release -p haitaka_learn --features anhoku -- trajectory-audit \
  --config haitaka_learn.anhoku-v0.6-phase8d-a.toml
cargo run --release -p haitaka_learn --features anhoku -- calibrate-labels \
  --config haitaka_learn.anhoku-v0.6-phase8d-a.toml
```

The audit is label-free, assigns two base/swapped pairs to every one of the 52
train and 12 OOD-v2 IDs, and writes opening coverage, deterministic trajectory
hashes, packed-board uniqueness, post-initial-coverage tranche yield, pair
symmetry, legal/scored/truncated candidate counts, score gaps, outcomes, and
rollout CPU telemetry. The repeat-yield gate is evaluated only after every ID
has completed its first pair.
Calibration regenerates one pair per ID for the predeclared 50k/100k/200k node
budgets. It cannot select a budget unless all 64 IDs produce at least one
matched root; otherwise it records a block requiring a revised calibration
contract.

Validate the configured suite without generating games:

```bash
cargo run -p haitaka_learn --features anhoku -- validate-openings \
  --config haitaka_learn.anhoku-v0.6.toml
```

Run the bounded Anhoku v0.6 generation smoke test with production data contracts:

```bash
cargo run --release -p haitaka_learn --features anhoku -- generate-data \
  --config haitaka_learn.anhoku-v0.6.smoke.toml --no-resume
```

Run the corresponding Phase 4 fixed-node smoke configuration with:

```bash
cargo run --release -p haitaka_learn --features anhoku -- generate-data \
  --config haitaka_learn.anhoku-v0.6-phase4.smoke.toml --no-resume
```

Final dataset manifests report `label_search_states`, `label_search_qnodes`,
their `label_search_total_nodes`, average `label_nodes_per_search`, and elapsed
label/rollout search seconds. `generation_cpu_seconds` is the sum of elapsed
teacher-search time across worker jobs; `elapsed_seconds` remains split wall
time. Rollout moves always retain their independent `rollout_search_depth`.

Run the Phase 5 qsearch-PV leaf smoke configuration with:

```bash
cargo run --release -p haitaka_learn --features anhoku -- generate-data \
  --config haitaka_learn.anhoku-v0.6-phase5.smoke.toml --no-resume
```

Leaf manifests use `training_trace_version = "qsearch-pv-v1"` and report root
ply bounds, leaf-distance bounds/mean, candidate count, and separate terminal
and mate-score rejection counts. The binary ABI stays 72 bytes: its ply remains
the sampling root ply, while leaf distance is aggregate audit metadata.

Suite files use one `<stable-opening-id><TAB><SFEN>` entry per line. Blank lines and
text after `#` are ignored. Validation rejects malformed SFENs, duplicate IDs,
duplicate canonical positions, missing kings, positions without a legal move, and
non-reversible Anhoku color swaps. Add a new file and `opening_suite_id` for any suite
change; do not edit an already-used suite version in place.

For Anhoku, adjacent games form a pair. Both select the same opening ID; the second
uses the versioned `anhoku-rotate180-color-swap-v1` transformation (rotate the board
180 degrees, exchange piece/hand colors, and exchange side to move). Shard and final
manifests contain the suite hash and per-game opening metadata.

Phase 8A uses `haitaka_learn/openings/anhoku-v2.tsv`. Its configs explicitly
freeze `anhoku-v2-053` through `anhoku-v2-064` as the 12-opening OOD-v2 split.
The generator records `candidate_identity_sha256` in every shard and final
manifest; compare root and leaf outputs before training with:

```bash
python3 scripts/phase8_prepare.py check-matched \
  --root-output out/anhoku-v0.6-phase8a-root \
  --leaf-output out/anhoku-v0.6-phase8a-leaf \
  --output out/anhoku-v0.6-phase8a-matched.json
```

The v0.6 configs also use `split_policy = "opening-group-hash-v1"`. Suite IDs are
ranked from `split_seed` before any game is generated, and each ID is assigned wholly
to train or validation. At least two validation groups are retained when the suite has
four or more IDs. This keeps a base/swapped pair—and every repeated game from the same
opening—on one side of the split. Manifests record both assigned ID lists, qualified
game IDs such as `train-0000000000`, and their empty intersection.

`shuffle_policy = "chunk-v1"` performs a deterministic external shuffle after shard
generation. It shuffles records inside fixed-size chunks and visits the chunk files by
a seeded affine permutation. The algorithm never loads a full shard or dataset. Its
documented heap bound for record and I/O buffers is
`shuffle_chunk_records * 72 + 131072` bytes; the config validator caps the record
payload at 1,000,000 records (about 68.7 MiB). Temporary chunk files live beside the
final dataset and are removed after assembly. Historical configs explicitly use
`independent-legacy` and `game-order-legacy`.

Data generation uses all available CPU cores by default. Pass `--jobs N` only
when you need to cap CPU, memory, or thermal load.

Generate only one lane of a distributed shard split:

```bash
cargo generate haitaka_learn.toml --shard 1/2
```

`--shard N/M` is 1-indexed. `--shard 3-5/8` runs the inclusive range covered
by `3/8`, `4/8`, and `5/8`. Shard lanes are contiguous ranges, not modulo
lanes, so the work covered by `--shard 4/4` can later be split between
`--shard 7/8` and `--shard 8/8`.

Pressing Ctrl-C during data generation starts a graceful stop. Already running
shards finish their current `.bin` writes and are kept; no new shards are
started. Press Ctrl-C again to terminate immediately.

Merge shard outputs copied back from multiple machines:

```bash
cargo merge haitaka_learn.toml --input path/to/machine-a-output --input path/to/machine-b-output
```

`merge-data` fails if shards disagree on the git revision or config hash and
does not expose an identity override. Sampling-policy and teacher-move contract
mismatches are also rejected. Regenerate mismatched shards rather than merging
unregistered identities.
Self-play move policy, split policy/seed, assigned opening groups, shuffle policy/seed,
and chunk size are checked in the same way.

Audit a completed dataset with deterministic JSON output:

```bash
cargo run -p haitaka_learn --features anhoku -- audit-data \
  --bin out/anhoku-v0.6/datasets/train.bin \
  --manifest out/anhoku-v0.6/datasets/train.json \
  --output out/anhoku-v0.6/datasets/train.audit.json
```

New manifests embed the seed, ruleset, feature family, sampling contract, opening
length, and teacher-move encoding. For a legacy manifest, add `--config FILE` to
recover seed, ruleset, feature family, and opening length. The report validates the
exact byte length and includes the file SHA-256, side/ply/outcome counters, score
statistics and nearest-rank quantiles, mate-like scores (`abs(score) >= 29000`),
clamped scores, nonzero teacher moves, samples taken during the opening, and
the position/trace policy with root-ply, leaf-distance, and rejection metadata.

Bundle generated data for a CUDA training host:

```bash
cargo bundle-pretrain haitaka_learn.toml
```

The bundle includes the config, configured `output_dir/datasets`, and optional
`paths.bootstrap_nnue`. The bundled config is rewritten to use archive-local
paths after extraction.

### Diagnostic checkpoint evaluation

Phase 7.1 configs add an explicit `training.initial_learning_rate`, optional
step-based `checkpoint_interval_steps`, `validation_interval_steps`, and
`max_steps`. Omitting these fields preserves the existing epoch checkpoint and
trainer defaults. A diagnostic config may also set
`paths.legacy_ood_validation_bin`; training then logs that two-opening set as
secondary OOD validation data.

After the trainer overlay is installed, evaluate any checkpoint without
starting training:

```bash
cargo run -p haitaka_learn --features anhoku -- evaluate-checkpoint \
  --config haitaka_learn.anhoku-v0.6-phase7.1-c.toml \
  --checkpoint out/anhoku-v0.6-phase7.1/lane-c/logs/.../checkpoints/step=2.ckpt
```

The resulting JSON contains deterministic ID and legacy-OOD losses. The OOD
loss is diagnostic only and must not select a Phase 7.1 checkpoint.

### 2. Train And Select The Best Checkpoint

Run this on the CUDA machine:

```bash
cd haitaka-variants
cargo train haitaka_learn.toml
```

This:

- reads `[rules].ruleset` from the config and builds the matching release
  `haitaka_cli` self-play binary
- launches trainer `train.py`
- watches for stable `.ckpt` files under the training logs directory
- exports every valid checkpoint into `artifacts/selection/candidates/`
- evaluates each new NNUE against the current incumbent using `haitaka_cli self-play`
- promotes a candidate only when the SPRT gate accepts it
- writes resumable selection state to `artifacts/selection/selection.json`
- copies the final selected model to `[export].output_name`

Useful overrides:

```bash
cargo train haitaka_learn.toml --selection-max-games 2048
cargo train haitaka_learn.toml --storage-saver
```

`--storage-saver` is conservative: it only removes checkpoint files for rejected
or dethroned candidates, and it keeps the selected checkpoint, current incumbent,
inconclusive checkpoints, and newest valid checkpoint for training resume.

### 3. Manual Train

Run this on the CUDA machine:

```bash
cd haitaka-variants
cargo run -p haitaka_learn -- train --config haitaka_learn.toml
```

This command:

- temporarily writes shogi-specific `variant.py` and `variant.h` into the trainer checkout
- restores those files afterward
- optionally builds the trainer fast data loader with `cmake`
- converts the bootstrap `.nnue` into `bootstrap.pt`
- launches trainer `train.py`

### 4. Manual Export

```bash
cd haitaka-variants
cargo run -p haitaka_learn -- export --config haitaka_learn.toml
```

### 5. Verify

```bash
cd haitaka-variants
cargo verify haitaka_learn.toml
```

### 6. One-shot pipeline

```bash
cd haitaka-variants
cargo run -p haitaka_learn --release -- pipeline --config haitaka_learn.toml
```

## Variant Workflows

Annan, Anhoku, Antouzai, Taimen, Haimen, Tenkyo, Kanan, and Anki share the same `HalfKAv2^` base block, but donor-rule runs add ruleset-specific donor geometry and must be built with the matching Haitaka feature enabled. Taimen and Haimen donate movement from an enemy piece (in front / behind) rather than a friendly one.

### 1. Switch config

Set:

```toml
[rules]
ruleset = "annan"   # or "anhoku" / "antouzai" / "taimen" / "haimen" / "tenkyo" / "tenjiku" / "anki"
# rule_id is only needed for a custom registry value, or for handicap+opening_sfen without a preset.
rule_id = 26

[training]
features = "HalfKAv2^+DonorSingleEff" # Antouzai uses DonorPairSlots; Anki uses DonorKnight8Slots
```

### 2. Generate variant data

```bash
cd haitaka-variants
cargo generate haitaka_learn.toml
```

`cargo generate` reads the ruleset from the config, so the same command works
for Annan, Anhoku, Antouzai, Taimen, Haimen, the Neko family, Tenkyo, Kanan,
and Anki while still using the matching feature and a release build.

### 3. Train / export / verify the variant run

```bash
cd haitaka-variants
cargo train haitaka_learn.toml
cargo run -p haitaka_learn --features annan -- export --config haitaka_learn.toml
cargo verify haitaka_learn.toml
```

The wrapper commands infer the matching feature from `[rules].ruleset`. Manual
`cargo run -p haitaka_learn` commands still need the matching `--features`
value.

## Notes On Labels

Current training entries contain:

- packed position
- teacher score
- ply index
- final game result

Current limitation:

- the trainer's 16-bit move field is not expressive enough for full shogi move encoding, so `haitaka_learn` currently writes `0` there
- manifests identify this as `teacher_move_encoding = "unavailable"`; zero must not be
  interpreted as a real move
- score/result-driven training remains supported, while teacher-move match-rate and
  smart capture/FEN skipping consumers are rejected for this record format

## Verification Behavior

`verify` checks that the exported net:

- parses through Haitaka's `NnueModel::from_bytes`
- evaluates fixed standard, handicap, Annan, Anhoku, and Antouzai SFENs
- optionally returns a legal search result for the configured ruleset

The report is written to:

`out/artifacts/verify.json`

## Practical Recommendation

Use this split:

- macOS / local laptop:
  - edit config
  - generate data
  - inspect manifests
  - verify exported nets
- Linux / CUDA trainer box:
  - install trainer deps
  - run `train`
  - run `export`
  - copy resulting `.nnue` back if needed
