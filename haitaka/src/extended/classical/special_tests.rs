use super::*;
use serde_json::{Value, json};

fn game<R: ClassicalRule>(
    side: u8,
    pieces: &[([u16; 2], &str, u8)],
    state: Value,
    hands: Value,
) -> ClassicalGame<R> {
    let pieces: Vec<_> = pieces
        .iter()
        .map(|&(at, piece, color)| json!({"at":at,"piece":piece,"color":color}))
        .collect();
    ClassicalGame::parse(
        &json!({
            "schemaVersion":3, "ruleId":R::ID,
            "position":{"sideToMove":side,"pieces":pieces,"state":state,"hands":hands}
        })
        .to_string(),
    )
    .unwrap()
}

fn mv<R: ClassicalRule>(from: [u16; 2], to: [u16; 2]) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::one(to), false)
}

fn apply<R: ClassicalRule>(game: &mut ClassicalGame<R>, action: ClassicalMove<R>) {
    let key = game.position_hash();
    let before = game.to_json();
    game.push(action);
    assert_eq!(
        ClassicalGame::<R>::parse(&game.to_json())
            .unwrap()
            .current(),
        game.current()
    );
    game.pop();
    assert_eq!(game.position_hash(), key);
    assert_eq!(game.to_json(), before);
    game.play(action).unwrap();
}

#[test]
fn alice_other_world_is_transparent_to_rays_and_has_its_own_pawn_files() {
    let mut game = game::<Alice>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([5, 8], "ag", 0),
            ([5, 6], "aa", 1),
            ([5, 4], "ae", 1),
            ([3, 7], "aa", 0),
        ],
        json!({"boardB":[[5,6],[9,1]]}),
        json!([{"aa":1},{}]),
    );
    let mirror: ClassicalMove<Alice> = serde_json::from_value(json!({
        "kind":"mirrorDrop","schemaVersion":3,"piece":"aa","to":[3,5]
    }))
    .unwrap();
    assert!(game.moves().contains(&mirror));
    assert!(
        !game
            .moves()
            .contains(&ClassicalMove::drop(PieceId(0), [3, 5]))
    );
    assert!(!game.moves().contains(&mv([5, 8], [5, 6])));
    assert!(game.moves().contains(&mv([5, 8], [5, 5])));
    assert!(!game.moves().contains(&mv([5, 8], [5, 3])));
    apply(&mut game, mv([5, 8], [5, 4]));
    assert!(game.current().mirror(Position::<Alice>::idx([5, 4])));
    assert_eq!(game.current().hands.count(0, PieceId(6)), 1);
}

#[test]
fn speed_allows_intermediate_check_but_requires_safety_to_finish_turn() {
    let pieces = [
        ([5, 9], "ah", 0),
        ([9, 9], "ah", 1),
        ([5, 8], "ae", 0),
        ([5, 1], "ag", 1),
        ([1, 7], "aa", 0),
        ([6, 7], "aa", 1),
    ];
    let pass = ClassicalMove::Pass { schema_version: 3 };
    let mut game = game::<Speed>(0, &pieces, json!({}), json!([{}, {}]));
    assert!(!game.moves().contains(&pass));
    apply(&mut game, mv([5, 8], [4, 8]));
    assert_eq!(game.current().side, 0);
    assert!(!game.moves().contains(&pass));
    assert!(!game.moves().contains(&mv([1, 7], [1, 6])));
    apply(&mut game, mv([4, 8], [5, 8]));
    assert!(!game.moves().contains(&mv([5, 8], [6, 7])));
    apply(&mut game, pass);
    assert_eq!(game.current().side, 1);
    assert!(game.moves().contains(&mv([5, 1], [5, 8])));
    apply(&mut game, mv([5, 1], [5, 8]));
    assert_eq!(game.current().side, 0);
}

#[test]
fn tokoyo_selects_only_native_small_pieces_and_moves_the_designated_royal() {
    let mut game = game::<Tokoyo>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 3], "ag", 0),
            ([2, 3], "co", 1),
            ([8, 2], "ae", 1),
            ([7, 3], "aa", 1),
            ([4, 3], "ad", 1),
            ([1, 4], "af", 1),
        ],
        json!({"native":[[8,2],[7,3]]}),
        json!([{}, {}]),
    );
    apply(&mut game, mv([5, 3], [5, 1]));
    assert_eq!(game.outcome(), Outcome::ONGOING);
    assert!(game.current().mandatory_special());
    let designate = ClassicalMove::Designate {
        schema_version: 3,
        at: [8, 2],
    };
    assert_eq!(
        game.moves(),
        vec![
            ClassicalMove::Designate {
                schema_version: 3,
                at: [7, 3]
            },
            designate
        ]
    );
    apply(&mut game, designate);
    assert_eq!(game.current().side, 1);
    apply(&mut game, mv([8, 2], [8, 3]));
    assert_eq!(game.current().state.designated[1], Some([8, 3]));
    assert!(game.moves().contains(&mv([5, 1], [5, 5])));
}

#[test]
fn hanno_counts_only_non_pawn_enemy_attacks_and_gives_friend_to_opponent() {
    let mut defended = game::<Hanno>(
        0,
        &[
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 2], "bm", 0),
            ([5, 8], "bm", 1),
            ([4, 2], "aa", 0),
        ],
        json!({}),
        json!([{}, {}]),
    );
    assert!(!defended.moves().contains(&mv([5, 2], [5, 1])));
    assert!(!defended.moves().contains(&mv([5, 2], [5, 3])));
    apply(&mut defended, mv([5, 2], [4, 2]));
    assert_eq!(defended.current().hands.count(1, PieceId(0)), 1);

    let only_pawn = game::<Hanno>(
        0,
        &[
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 5], "bm", 0),
            ([5, 8], "bm", 1),
            ([5, 4], "aa", 1),
            ([1, 7], "aa", 0),
        ],
        json!({}),
        json!([{}, {}]),
    );
    assert!(!only_pawn.moves().contains(&mv([1, 7], [1, 6])));
}

#[test]
fn duck_must_be_relocated_after_each_move_except_a_king_capture() {
    let mut opening = ClassicalGame::<Duck>::start();
    assert_eq!(opening.moves().len(), 30);
    apply(&mut opening, mv([7, 7], [7, 6]));
    assert_eq!(opening.current().side, 0);
    assert_eq!(opening.moves().len(), 41);
    apply(&mut opening, ClassicalMove::drop(PieceId(14), [5, 5]));
    assert_eq!(opening.current().side, 1);
    apply(&mut opening, mv([3, 3], [3, 4]));
    assert_eq!(opening.moves().len(), 40);
    apply(&mut opening, mv([5, 5], [3, 3]));
    assert_eq!(opening.current().side, 0);

    let mut terminal = game::<Duck>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([1, 1], "ah", 1),
            ([1, 3], "ag", 0),
            ([4, 5], "1g", 9),
            ([4, 8], "ag", 0),
        ],
        json!({}),
        json!([{}, {}]),
    );
    assert!(!terminal.moves().contains(&mv([4, 8], [4, 5])));
    assert!(!terminal.moves().contains(&mv([4, 8], [4, 4])));
    let result = terminal.search(2, 2_000, 10_000).unwrap();
    assert!(
        matches!(result.best_move, Some(ClassicalMove::Move { from: [1,3], path, .. }) if path[..] == [[1,1]])
    );
    apply(&mut terminal, mv([1, 3], [1, 1]));
    assert_eq!(terminal.outcome(), Outcome::win(0));
    assert!(terminal.moves().is_empty());
}

#[cfg(feature = "classical-nnue")]
#[test]
fn incremental_nnue_rows_match_full_rows_for_each_turn_phase() {
    use super::nnue::FeatureLayout;
    use std::collections::BTreeSet;

    fn check<R: ClassicalRule>(mut game: ClassicalGame<R>, action: ClassicalMove<R>) {
        let layout = FeatureLayout::<R>::new().unwrap();
        let before = game.current().clone();
        game.play(action).unwrap();
        let mut rows: [BTreeSet<u16>; 2] =
            std::array::from_fn(|i| layout.rows(&before, i as u8).collect());
        layout.update(&before, game.current(), action, |color, row, add| {
            if add {
                assert!(rows[color].insert(row));
            } else {
                assert!(rows[color].remove(&row));
            }
        });
        for (i, rows) in rows.into_iter().enumerate() {
            assert_eq!(rows, layout.rows(game.current(), i as u8).collect());
        }
    }

    check(ClassicalGame::<Alice>::start(), mv([7, 7], [7, 6]));
    check(ClassicalGame::<Speed>::start(), mv([7, 7], [7, 6]));
    let mut speed = ClassicalGame::<Speed>::start();
    speed.play(mv([7, 7], [7, 6])).unwrap();
    check(speed, ClassicalMove::Pass { schema_version: 3 });
    check(ClassicalGame::<Tokoyo>::start(), mv([7, 7], [7, 6]));
    let tokoyo = game::<Tokoyo>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 2], "dh", 0),
            ([2, 3], "co", 1),
            ([8, 2], "ae", 1),
        ],
        json!({"native":[[8,2]]}),
        json!([{}, {}]),
    );
    let capture = mv([5, 2], [5, 1]);
    check(tokoyo.clone(), capture);
    let mut tokoyo = tokoyo;
    tokoyo.play(capture).unwrap();
    check(
        tokoyo,
        ClassicalMove::Designate {
            schema_version: 3,
            at: [8, 2],
        },
    );
    check(ClassicalGame::<Duck>::start(), mv([7, 7], [7, 6]));
    let mut duck = ClassicalGame::<Duck>::start();
    duck.play(mv([7, 7], [7, 6])).unwrap();
    check(duck, ClassicalMove::drop(PieceId(14), [5, 5]));
    let hanno = game::<Hanno>(
        0,
        &[
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 2], "bm", 0),
            ([5, 8], "bm", 1),
            ([4, 2], "aa", 0),
        ],
        json!({}),
        json!([{}, {}]),
    );
    check(hanno, mv([5, 2], [4, 2]));
}

#[test]
fn opening_perft_matches_shogitter() {
    fn perft<R: ClassicalRule>(one: u64, two: u64) {
        let mut game = ClassicalGame::<R>::start();
        assert_eq!(game.perft(1), one, "{}", R::NAME);
        assert_eq!(game.perft(2), two, "{}", R::NAME);
    }
    perft::<Alice>(30, 900);
    perft::<Speed>(30, 98);
    perft::<Tokoyo>(27, 729);
    perft::<Hanno>(26, 675);
    perft::<Duck>(30, 1230);
}

#[test]
fn tokoyo_nominates_before_a_lions_second_step_after_a_king_capture() {
    let mut game = game::<Tokoyo>(
        0,
        &[
            ([1, 9], "ah", 0),
            ([2, 2], "co", 1),
            ([8, 4], "ai", 1),
            ([5, 5], "dh", 0),
            ([5, 4], "ah", 1),
            ([6, 3], "ad", 1),
        ],
        json!({"native":[[8,4],[6,3]]}),
        json!([{}, {}]),
    );
    apply(&mut game, mv([5, 5], [5, 4]));
    assert_eq!(game.current().side, 0);
    assert_eq!(game.moves().len(), 2);
    assert!(
        game.moves()
            .iter()
            .all(|m| matches!(m, ClassicalMove::Designate { .. }))
    );
    apply(
        &mut game,
        ClassicalMove::Designate {
            schema_version: 3,
            at: [8, 4],
        },
    );
    assert_eq!(game.current().side, 0);
    assert!(
        game.moves()
            .contains(&ClassicalMove::Pass { schema_version: 3 })
    );
    assert!(!game.moves().contains(&mv([5, 4], [7, 4])));
    apply(&mut game, mv([5, 4], [6, 3]));
    assert_eq!(game.current().side, 1);
    assert_eq!(game.current().state.designated[1], Some([8, 4]));
}

#[test]
fn speed_repetition_is_counted_at_turn_boundaries() {
    let mut game = ClassicalGame::<Speed>::start();
    apply(&mut game, mv([2, 8], [1, 8]));
    for _ in 0..7 {
        apply(&mut game, mv([1, 8], [2, 8]));
        apply(&mut game, mv([2, 8], [1, 8]));
        assert_eq!(game.outcome(), Outcome::ONGOING);
    }
    assert!(
        game.moves()
            .contains(&ClassicalMove::Pass { schema_version: 3 })
    );
}

/// Search sees a speed turn as one move: every chain of quiet steps that may
/// end with a pass, plus the turn-ending first actions, and nothing else.
#[test]
fn speed_search_moves_are_whole_turns() {
    let pieces = [
        ([5, 9], "ah", 0),
        ([9, 9], "ah", 1),
        ([5, 8], "ae", 0),
        ([5, 1], "ag", 1),
        ([1, 7], "aa", 0),
        ([6, 7], "aa", 1),
    ];
    let game = game::<Speed>(0, &pieces, json!({}), json!([{}, {}]));
    let turns = SearchGame::moves(&game, usize::MAX, &mut || false).unwrap();
    // Reference: walk every quiet chain with the rule's own actions.
    let mut expected = std::collections::BTreeSet::new();
    for first in game.moves() {
        let next = game.current().classical_apply(first);
        let ClassicalMove::Move { from, .. } = first else {
            expected.insert(first);
            continue;
        };
        if !next.continuing_speed() {
            expected.insert(first);
            continue;
        }
        let mut seen = vec![from, first.destination()];
        let mut stack = vec![next];
        while let Some(p) = stack.pop() {
            for m in p.classical_moves(usize::MAX, &mut || false).unwrap() {
                match m {
                    ClassicalMove::Pass { .. } => {
                        let end = Speed::special(&p.state).moving.unwrap();
                        expected.insert(ClassicalMove::board(from, Path::two(end, end), false));
                    }
                    _ if !seen.contains(&m.destination()) => {
                        seen.push(m.destination());
                        stack.push(p.classical_apply(m));
                    }
                    _ => {}
                }
            }
        }
    }
    let got: std::collections::BTreeSet<_> = turns.iter().copied().collect();
    assert_eq!(got.len(), turns.len());
    assert_eq!(got, expected);
    // The king walk 5-8 → 4-8 → 5-8 ends nowhere new, and a turn may not
    // end with the king left in check.
    for &turn in &turns {
        let mut after = ClassicalGame::<Speed>::parse(&game.to_json()).unwrap();
        SearchGame::push(&mut after, turn);
        assert_eq!(after.current().side, 1, "{turn:?}");
        assert!(!after.current().special_threatened(0), "{turn:?}");
        // The reported steps are legal actions that end the same turn.
        let steps = SearchGame::root_turn(&game, turn);
        let mut walked = ClassicalGame::<Speed>::parse(&game.to_json()).unwrap();
        let mut squares = vec![];
        for &step in &steps {
            assert_eq!(walked.current().side, 0, "{turn:?} -> {steps:?}");
            walked.play(step).unwrap();
            if let ClassicalMove::Move { .. } = step {
                assert!(!squares.contains(&step.destination()), "{steps:?}");
                squares.push(step.destination());
            }
        }
        assert_eq!(walked.current(), after.current(), "{turn:?} -> {steps:?}");
    }
}

/// Two walks to the same square leave different squares to walk on to, so a
/// table entry kept (`keeptt`) from one must not answer for the other: its
/// best move can be a turn that `root_turn` cannot find a walk for.
#[test]
fn speed_position_key_separates_walks() {
    let pieces = [([5, 9], "ah", 0), ([5, 1], "ah", 1), ([5, 8], "ae", 0)];
    let walk = |squares: &[[u16; 2]]| {
        let mut game = game::<Speed>(0, &pieces, json!({}), json!([{}, {}]));
        for step in squares.windows(2) {
            game.play(mv(step[0], step[1])).unwrap();
        }
        game
    };
    let left = walk(&[[5, 8], [4, 7], [5, 6]]);
    let right = walk(&[[5, 8], [6, 7], [5, 6]]);
    assert!(left.current().continuing_speed());
    let turns = |g: &ClassicalGame<Speed>| SearchGame::moves(g, usize::MAX, &mut || false).unwrap();
    assert_ne!(turns(&left), turns(&right));
    assert_ne!(left.position_key(), right.position_key());
    // The order of the squares does not matter, and a finished turn forgets them.
    let one = walk(&[[5, 8], [4, 7], [5, 7], [5, 6]]);
    let other = walk(&[[5, 8], [5, 7], [4, 7], [5, 6]]);
    assert_eq!(one.position_key(), other.position_key());
    let finish = |mut g: ClassicalGame<Speed>| {
        g.play(ClassicalMove::Pass { schema_version: 3 }).unwrap();
        g.position_key()
    };
    assert_eq!(finish(left), finish(right));
}

/// The table kept from one walk must not answer a search after another: here
/// the best turn of the first walk ends on a square the second one has left,
/// and `root_turn` found no walk there.
#[test]
fn speed_kept_table_returns_reachable_turns() {
    use crate::extended::search::{JsonPruning, set_json_pruning, take_kept_table};
    set_json_pruning(JsonPruning::ALL);
    let left = [[5, 8], [6, 8], [5, 7]];
    let right = [[5, 8], [4, 8], [5, 7]];
    for (bishop, walks) in [([1, 5], [left, right]), ([9, 5], [right, left])] {
        let pieces = [
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 8], "ae", 0),
            (bishop, "af", 1),
        ];
        take_kept_table();
        for walk in walks {
            let mut game = game::<Speed>(0, &pieces, json!({}), json!([{}, {}]));
            for step in walk.windows(2) {
                game.play(mv(step[0], step[1])).unwrap();
            }
            let best = game.search(2, u32::MAX, 3000).unwrap().best_move.unwrap();
            assert!(game.moves().contains(&best), "{bishop:?}: {best:?}");
        }
    }
    take_kept_table();
    set_json_pruning(JsonPruning::default());
}

/// Self-play by search must finish its turns: a search that spends a ply per
/// step never passes, since one more own step always hides the reply.
#[test]
fn speed_search_passes_within_a_few_steps() {
    let mut game = ClassicalGame::<Speed>::start();
    let mut steps_in_turn = 0;
    for _ in 0..80 {
        if game.outcome() != Outcome::ONGOING {
            break;
        }
        let side = game.current().side;
        let result = game.search(100, u32::MAX, 3000).unwrap();
        let best = result.best_move.unwrap();
        // The whole turn ends without another search.
        let mut turn = ClassicalGame::<Speed>::parse(&game.to_json()).unwrap();
        assert!(result.best_turn.is_empty() || result.best_turn[0] == best);
        for &step in &result.best_turn {
            assert_eq!(turn.current().side, side);
            turn.play(step).unwrap();
        }
        assert!(result.best_turn.is_empty() || turn.current().side != side);
        assert!(
            matches!(best, ClassicalMove::Move { path, .. } if path.len() == 1)
                || !matches!(best, ClassicalMove::Move { .. })
        );
        game.play(best).unwrap();
        steps_in_turn = if game.current().side == side {
            steps_in_turn + 1
        } else {
            0
        };
        assert!(steps_in_turn < 20, "turn did not end");
    }
}

/// A mated side has legal steps but no turn it may end: search has no move for
/// it, and the winning side must see the mate.
#[test]
fn speed_search_knows_mate() {
    let mut pieces = vec![
        ([9, 9], "ah", 0),
        ([1, 3], "aa", 0),
        ([1, 1], "ah", 1),
        ([2, 1], "ac", 1),
        ([2, 2], "aa", 1),
    ];
    let mut mating = game::<Speed>(0, &pieces, json!({}), json!([{"ae": 1}, {}]));
    let result = mating.search(2, u32::MAX, 0).unwrap();
    assert!(result.score > 29_000, "score {}", result.score);

    pieces.push(([1, 2], "ae", 0));
    let mut mated = game::<Speed>(1, &pieces, json!({}), json!([{}, {}]));
    assert_eq!(mated.outcome(), Outcome::ONGOING);
    assert!(!mated.moves().is_empty());
    let result = mated.search(2, u32::MAX, 0).unwrap();
    assert!(result.best_move.is_none());
}

#[test]
fn hanno_rejects_a_pawn_drop_that_blocks_the_last_anti_king_attack_and_mates() {
    let mut game = ClassicalGame::<Hanno>::start();
    for (from, to, promotion) in [
        ([2, 7], [2, 6], false),
        ([5, 8], [4, 8], false),
        ([2, 6], [2, 5], false),
        ([4, 8], [3, 8], false),
        ([2, 5], [2, 4], false),
        ([3, 8], [2, 7], false),
        ([2, 4], [2, 3], true),
        ([2, 7], [2, 6], false),
    ] {
        game.play(ClassicalMove::board(from, Path::one(to), promotion))
            .unwrap();
    }
    let pawn = ClassicalMove::drop(PieceId(0), [2, 7]);
    assert!(game.play(pawn).is_err());
}
