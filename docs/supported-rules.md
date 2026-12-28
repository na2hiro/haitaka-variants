# Supported Rules

- (default:) 本将棋
- `kyoto`, `kinkei-mai`, `microshogi`, `kyoto-minishogi`: the remaining reversible small-board games, Shogitter IDs 19, 123, 98 and 125. See [rules, JSON and validation](flip-small-shogi.md).
- `minishogi`: 5五将棋 (Shogitter rule 51), with a compact 64-bit board, a one-rank promotion zone, and Shogitter-compatible repetition. See [the rule and storage documentation](minishogi.md).
- `yonin-shogi`, `yonin-doubles`, `yonin-true-doubles`, `goban-yonin-shogi`: 四人将棋, 四人将棋（ダブルス）, 四人将棋（真ダブルス）, and 五盤四人将棋 (Shogitter IDs 27, 118, 124 and 169). See [rules, JSON, and NNUE training](four-player-shogi.md).
- `yonin-medamagaeru`: 四人めだまがえる (Shogitter ID 122). See [the ranking rules, JSON and validation](four-player-shogi.md#四人めだまがえる).
- `shogi-3d`, `minishogi-3d`: 三次元将棋 and 三次元5五将棋 (Shogitter IDs 166 and 170). See [coordinates, training and benchmarks](movement-rules.md#三次元将棋三次元5五将棋).
- `kerorinmura`, `medamagaeru`: けろりんむら and めだまがえる (Shogitter IDs 120 and 121). See [rules, JSON, benchmarks and validation](movement-rules.md#けろりんむらめだまがえる).
- `random-shogi`: ランダム将棋 (Shogitter ID 107). The player picks a piece and it lands on a random square of its reach, so the search is an expectimax and `bestMove` names a choice, not a destination. See [the search, JSON contract and training](random-shogi.md).
- `gorimuchu`: 五里霧中将棋 (Shogitter ID 178). A player sees only their own pieces and the squares those pieces reach, so a bot is given the views it was shown (`search_views_json`), not the position; `search_json` sees everything and is for analysis only. See [the belief model, search, JSON contract and training](gorimuchu.md).
- `annan`: 安南将棋. When a piece B is placed behind a piece A and they're on the same side, A moves as if it's B.
- `anhoku`: 安北将棋. When a piece B is placed in front of a piece A and they're on the same side, A moves as if it's B.
- `antouzai`: 安東西将棋. Friendly pieces immediately left and right of A donate movement to A. If both adjacent donors exist, A can move as the union of both donor movement types.
- `anki`: 安騎将棋. Friendly pieces on chess-knight squares donate movement. If at least one donor exists, donor movement replaces native movement.
- `tenjiku`: 加南将棋 (Kanan Shogi, ID 56). The legacy identifier is retained for builds and training data. Same behind-friendly donor geometry as Annan, but the moving piece keeps its native movement in addition to the donor movement.
- `taimen`: 対面将棋. When an enemy piece B is placed in front of a piece A, A moves as if it's B (and, symmetrically, B moves as if it's A). The donor is the opponent's piece directly ahead; the mutual swap follows automatically because each piece looks at the enemy facing it.
- `haimen`: 背面将棋. When an enemy piece B is placed behind a piece A, A moves as if it's B (and, symmetrically, B moves as if it's A). The donor is the opponent's piece directly behind.
- `neko`: ネコ将棋. Within each file, look at a maximal vertical run of contiguous **friendly** pieces. The 1st piece from the top swaps abilities with the 1st from the bottom, the 2nd with the 2nd, and so on. The middle piece of an odd-length run keeps its native movement.
- `nekoneko`: ネコネコ将棋. Same as `neko` but a run is any maximal vertical run of contiguous pieces **regardless of color** (only an empty square breaks a run), so a piece's partner may be an enemy.
- `yokoneko`: 横ネコ将棋. Same as `neko` but runs are **horizontal** (within a rank): the 1st piece from the left swaps abilities with the 1st from the right, and so on.
- `yokonekoneko`: 横ネコネコ将棋. Same as `nekoneko` but **horizontal**.
- `tenkyo`: 点鏡将棋. A piece moves as the piece on the point-symmetric square around 5,5, regardless of color. The center square reflects to itself.

The piece-influence (donor) feature flags are mutually exclusive, but they are
orthogonal to the following win-condition and king-constraint features:

- `oute`: the previous mover wins immediately by giving check.
- `sanmaime`: the previous mover wins when their total hand reaches three pieces.
- `inochinotokin`: the previous mover wins when they have made a Tokin.
- `tennouzan`: 天王山の玉 (rule ID 172). The previous mover also wins by legally moving their physical King to 55 (USI `5e`). Normal checkmate still wins. Another piece borrowing King movement does not satisfy this condition.
- `shihonkangen`: the previous mover loses when their total hand reaches five pieces.
- `ningenshogi`: normal checkmate is reversed until **both players** have moved
  every original, uncaptured piece. If either player has an original piece on
  the board that has never moved, the checkmating player loses, even if that
  player has already completed their own moves.
- `tesushogi`: 手数将棋 (rule ID 162). White wins after 49, 99, or 149
  individual moves unless the final move has already ended the game by mate.
  The default is 49; select the limit with `Board::set_move_limit` or USI
  `setoption name MoveLimit value 99` **before** sending `position`.
  Replay from the initial SFEN with its complete move list to preserve elapsed
  moves; the SFEN move number is the next move (played plies + 1).
  Repetition and perpetual-check adjudication are disabled. Elapsed moves and
  the selected limit participate in board and search keys. DFPN returns
  `unknown` / `unsupported-ruleset`; gameplay uses alpha-beta search.
- `igyoku`: the physical King cannot move.
- `hitomasuou`: the physical King may only move within the six squares on files
  4--6 and its two home ranks.

Multiple outcome conditions may be enabled together. Immediate losses take
precedence over immediate wins triggered by the same move; otherwise enabled
immediate wins are combined with OR. Human Shogi modifies only the normal
checkmate outcome.
At most one donor and one king constraint may be enabled. Concrete features
automatically enable the internal `donor-category`, `win-condition-category`,
or `king-constraint-category` marker; those markers must not be selected
directly. `annan` keeps its custom start position; the other variants currently
use the standard shogi start position until variant-specific openings are documented.

For rule 172, build with `--features tennouzan` and set the learning config's
rules section to:

```toml
[rules]
ruleset = "standard"
win_conditions = ["tennouzan"]
rule_id = 172
```

Package the corresponding browser engine with:

```console
cargo xtask package --ruleset standard+tennouzan --rule-id 172
```

As with other composite profiles, the rule ID is explicit. A center-reaching
move must still obey the active movement and King-safety rules. Other donor
or outcome features can be combined with `tennouzan` using the same profile
mechanism; immediate-loss conditions keep their precedence.

Position-based outcomes are checked before the normal no-legal-move ending.
`Board::winner()` returns the winning color directly; `GameStatus::WonBySideToMove`
represents rules such as `shihonkangen` where the previous mover lost.

Human Shogi requires original-piece movement history. `Board` tracks a
bitboard of original pieces that have not moved or been captured, and includes
it in position identity and the transposition hash. Because SFEN has no field
for this history, every board piece in a newly parsed SFEN is treated as not yet
moved. Drops never become part of this requirement. DFPN remains a
checking-move solver and validates that the reconstructed line actually names
the attacker as `Board::winner()`, so a Human Shogi or Capital Return reversal
is rejected. It is still not a complete solver for plans requiring non-checking
preparation. Stateful CLI/WASM searches pass `Board` directly, and external USI
self-play replays the base SFEN plus its full move list so Human Shogi history is
preserved across searches.

Small-board and historical rule modes use their own compile-time board geometry and start position. `annan` keeps its custom start position; the other 9x9 donor modes use the standard shogi start position.

`taimen` and `haimen` are "donor" variants like `annan`/`anhoku`, but the donating piece is an enemy rather than a friendly piece, and captures, promotion, and drops still use the physical moving piece.

The `neko` family is also a "donor" family — a piece adopts only its partner's movement *pattern* while moving in its own direction, and captures, promotion, and drops still use the physical piece — but the partner is found by **run reflection** (board-dependent) rather than a fixed adjacent square. Because removing, adding, or relocating any piece can re-segment a run and change another piece's effective movement, the `neko` move generator does not track pins and instead verifies king safety by replaying every candidate move. This is correctness-first; the resulting move generation is significantly slower than the fixed-offset variants and performance optimization is deferred.

`tenkyo`, `tenjiku`, and `anki` also use correctness-first replay filtering for legal move generation because a move can change donor relationships outside ordinary pin and interposition masks.

`haitaka_learn` covers NNUE data generation, training orchestration, export, and verification for the rule modes above except `tesushogi` and `tenjiku-mate`. Tesu Shogi currently uses handcrafted evaluation and does not enable a learning workflow. Use the matching Cargo feature for variant workflows. The small-net commands (`small-net-generate`, `small-net-export-features`) and `scripts/small_net_train.py` do cover `tenjiku-mate`, with a plain KingFreeA net (no donor block).

Minishogi and historical shogi use handcrafted evaluation; dedicated NNUE training is a later step.

## Tenjiku Shogi

`tenjiku-mate` implements [Shogitter rule 176](https://github.com/na2hiro/shogitter/pull/958)
on the standard 9×9 starting position. While in check, the king moves only
as the checking pieces, including their promoted movement, using the king's
own orientation. The king keeps its identity and resumes its usual movement
after the check is resolved. King safety and checkmate use the full post-move
attack map.

```sh
cargo run -p haitaka_cli --features tenjiku-mate -- usi
cargo xtask package --ruleset tenjiku-mate
```

The CLI and WASM use the standard USI/SFEN formats. They can search with the
handcrafted evaluator. `haitaka_learn` does not yet offer a dedicated training profile for ID 176.

## Historical shogi

The compile-time `heian-8x8`, `heian-9x8` and `heian-9x9` modes support Shogitter rules 12, 13 and 14. They discard captures, promote to canonical golds and draw with only kings remaining. See [Heian rules and verification](heian.md) for usage and [the roadmap](../plans/historical-shogi/README.md) for later stages.

The `shoshogi` (43) and `chushogi` (48) modes support multiple royal pieces and completed lion turns through explicit JSON APIs. See [Sho](shoshogi.md) and [Chu](chushogi.md).

The `torishogi` (16), `washogi` (50), `heian-dai` (15) and `daishogi` (49) modes use JSON v3 with rule-local piece IDs. Tori includes reserves and drops; Heian Dai and Dai preserve ambiguous promotion origins. All use handcrafted evaluation. See [adopted rules, API and verification](classical-stage4.md).

The `tenjiku-dai` mode supports Tenjiku Daishogi (59), with ordered freezing/burning effects, up to three hops per turn and JSON v4. Its rule ID and protocol are separate from Kanan Shogi (`tenjiku`, ID 56) and Tenjiku Shogi (`tenjiku-mate`, ID 176). See [adopted rules and verification](tenjiku-dai.md).

The `dai-dai` mode supports Dai Dai Shogi (60) on a 17x17 board, with mandatory capture promotions, atomic hook rays, three-hop komainu turns and JSON v4. See [adopted rules and verification](dai-dai.md).

The `maka-dai-dai` mode supports Maka Dai Dai Shogi (61) on a 19x19 board, with capture-dependent conversions, ambiguous gold origins, emperor movement and JSON v4. See [adopted rules and verification](maka-dai-dai.md).

The `taishogi` mode supports Tai Shogi (63) on a 25x25 board, with the royal set ix/cg/uc, Maka-style conversions, gold/elephant promotion origins and JSON v4. See [adopted rules and verification](taishogi.md).

The `taikyoku` mode supports Taikyoku Shogi (64) on a 36x36 board, with four-hop Bunju turns, transit captures, finite jumps, 11-rank optional promotions and JSON v5. This completes all 14 historical shogi rules. See [adopted rules and verification](taikyoku.md).

Historical move generation uses direct royal attack checks, incremental search keys,
shared turn effects and reversible small deltas while preserving the public protocols.
See [performance measurements and compatibility checks](historical-shogi-performance.md)
for the 32-rule perft comparison, fixed midgame/pending inputs and actual WASM results.

## Capture and hand rules

Seven additional composable rules are supported: `nakamaware`, `fushiyo`,
`share`, `zoshoku`, `babanuki`, `tensuu`, and `suika`. See
[Composable hand rules](hand-rules.md) for precise behavior, configuration,
composition constraints, NNUE compatibility, and verification commands.

## Additional ordinary-movement rules

Fifteen additional rules cover promotion/file constraints, custom pieces, capture restrictions, rectangular boards, Dobutsu try wins and compulsory capture. See [Ordinary shogi rules](ordinary-shogi-rules.md) for features, precise core-compatible behavior and verification.
