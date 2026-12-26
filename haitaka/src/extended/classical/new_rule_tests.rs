use super::{compiled::*, *};
#[cfg(any(
    feature = "mini-xiangqi-1",
    feature = "nitesashishogi",
    feature = "volleyball"
))]
use serde_json::json;

#[cfg(not(feature = "nitesashishogi"))]
fn mv(from: [u16; 2], to: [u16; 2]) -> ClassicalMove<Selected> {
    ClassicalMove::board_turn(from, TurnPath::one(to), false)
}

#[cfg(any(feature = "hasamishogi", feature = "hasami-tenbin-hashiotoshi"))]
#[test]
fn winning_capture_removes_pieces_and_ends_game() {
    let moves = if Selected::HASAMI_TENBIN {
        vec![
            ([5, 9], [5, 2]),
            ([6, 1], [6, 3]),
            ([4, 9], [4, 2]),
            ([6, 3], [5, 3]),
            ([6, 9], [6, 1]),
        ]
    } else {
        vec![
            ([9, 9], [9, 6]),
            ([9, 1], [9, 5]),
            ([9, 6], [1, 6]),
            ([9, 5], [9, 9]),
            ([3, 9], [3, 6]),
            ([3, 1], [3, 5]),
            ([3, 6], [2, 6]),
            ([3, 5], [3, 9]),
        ]
    };
    let mut game = CompiledGame::start();
    for (from, to) in moves {
        assert_eq!(game.outcome(), Outcome::ONGOING);
        game.play(mv(from, to)).unwrap();
    }
    assert_eq!(
        game.outcome(),
        Outcome::win(if Selected::HASAMI_TENBIN { 0 } else { 1 })
    );
    assert!(game.moves().is_empty());
    assert_eq!(
        CompiledGame::parse(&game.to_json()).unwrap().outcome(),
        game.outcome()
    );
}

#[cfg(feature = "mini-xiangqi-1")]
#[test]
fn facing_kings_and_blocked_shaped_moves() {
    let game = CompiledGame::parse(
        &json!({
            "schemaVersion": 3, "ruleId": 100,
            "position": {
                "sideToMove": 0, "state": {}, "hands": [{}, {}],
                "pieces": [
                    {"at":[3,6],"piece":"yr","color":0},
                    {"at":[3,1],"piece":"yr","color":1},
                    {"at":[3,4],"piece":"yv","color":0},
                    {"at":[5,6],"piece":"yu","color":0},
                    {"at":[4,5],"piece":"yt","color":0},
                    {"at":[4,4],"piece":"yx","color":0},
                    {"at":[1,6],"piece":"yw","color":0},
                    {"at":[1,4],"piece":"ys","color":1},
                    {"at":[1,2],"piece":"yx","color":1}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    let moves = game.moves();
    assert!(!moves.contains(&mv([3, 4], [2, 4])));
    assert!(moves.contains(&mv([3, 4], [3, 3])));
    assert!(!moves.contains(&mv([4, 5], [5, 3])));
    assert!(!moves.contains(&mv([5, 6], [3, 4])));
    assert!(!moves.contains(&mv([1, 6], [1, 4])));
    assert!(!moves.contains(&mv([1, 6], [1, 3])));
    assert!(moves.contains(&mv([1, 6], [1, 2])));
}

#[cfg(any(feature = "nitesashishogi", feature = "volleyball"))]
#[test]
fn search_finds_a_win_across_two_moves_by_the_same_player() {
    let (side, state, pieces) = if Selected::DISTINCT_MOVERS {
        (
            0,
            json!({"phase":1,"spent":[[9,7],null]}),
            json!([
                {"at":[9,9],"piece":"ah","color":0},
                {"at":[3,4],"piece":"ah","color":1},
                {"at":[1,4],"piece":"ag","color":0},
                {"at":[2,4],"piece":"ac","color":0},
                {"at":[9,7],"piece":"aa","color":0}
            ]),
        )
    } else {
        (
            1,
            json!({"phase":1}),
            json!([
                {"at":[9,1],"piece":"ah","color":1},
                {"at":[2,4],"piece":"ah","color":0},
                {"at":[1,3],"piece":"ag","color":1}
            ]),
        )
    };
    let mut game = CompiledGame::parse(
        &json!({
            "schemaVersion": 3, "ruleId": Selected::ID,
            "position": {"sideToMove":side,"state":state,"hands":[{},{}],"pieces":pieces}
        })
        .to_string(),
    )
    .unwrap();
    let root = game.to_json();
    assert!(!SearchGame::push_null(&mut game));
    assert_eq!(game.to_json(), root);
    let result = game.search(2, 10_000, 100_000).unwrap();
    assert_eq!(game.to_json(), root);
    assert_eq!(result.score, MATE - 2);
    let pruning = search::json_pruning();
    search::set_json_pruning(search::JsonPruning::ALL);
    let pruned = game.search(2, 10_000, 100_000);
    search::set_json_pruning(pruning);
    assert_eq!(pruned.unwrap().score, MATE - 2);
    assert_eq!(game.to_json(), root);
    game.play(result.best_move.unwrap()).unwrap();
    assert_eq!(game.side_to_move(), side);
    let finish = game.search(1, 10_000, 100_000).unwrap();
    game.play(finish.best_move.unwrap()).unwrap();
    assert_eq!(game.outcome(), Outcome::win(side));
}

#[cfg(feature = "volleyball")]
#[test]
fn drops_and_promotions_lock_the_landing_square_for_the_turn() {
    let mut game = CompiledGame::start();
    game.play(mv([7, 7], [7, 6])).unwrap();
    let bishop = ClassicalMove::board_turn([8, 8], TurnPath::one([3, 3]), true);
    game.play(bishop).unwrap();
    assert!(game.play(mv([3, 3], [5, 1])).is_err());
    game.play(mv([1, 7], [1, 6])).unwrap();
    game.play(mv([2, 2], [3, 3])).unwrap();
    let bishop_drop = ClassicalMove::drop(PieceId(4), [9, 5]);
    game.play(bishop_drop).unwrap();
    assert!(game.play(mv([9, 5], [5, 9])).is_err());
    let resumed = CompiledGame::parse(&game.to_json()).unwrap();
    assert_eq!(resumed.moves(), game.moves());
    assert_eq!(resumed.position_hash(), game.position_hash());
}

#[cfg(feature = "volleyball")]
#[test]
fn the_opening_search_can_label_a_position_at_the_start_of_a_turn() {
    let mut game = CompiledGame::start();
    let result = game.search(4, 10_000, 3000).unwrap();
    assert!(result.completed_depth > 0);
    assert!(game.moves().contains(&result.best_move.unwrap()));
}

#[cfg(feature = "volleyball")]
#[test]
fn main_search_uses_two_quiet_actions_to_open_a_royal_capture() {
    let mut game = CompiledGame::parse(
        &json!({
            "schemaVersion": 3, "ruleId": Selected::ID,
            "position": {
                "sideToMove":0, "state":{"phase":0}, "hands":[{},{}],
                "pieces":[
                    {"at":[9,9],"piece":"ah","color":0},
                    {"at":[6,6],"piece":"ah","color":1},
                    {"at":[1,6],"piece":"ag","color":0},
                    {"at":[2,6],"piece":"ae","color":0},
                    {"at":[4,6],"piece":"ae","color":0}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    let result = game.search(2, 10_000, 100_000).unwrap();
    assert_eq!(result.score, MATE - 3);
}

#[cfg(feature = "mini-xiangqi-1")]
#[test]
fn no_move_does_not_override_the_reference_capture_rule() {
    let mut game = CompiledGame::parse(
        &json!({
            "schemaVersion": 3, "ruleId": Selected::ID,
            "position": {
                "sideToMove": 0, "state": {}, "hands": [{}, {}],
                "pieces": [
                    {"at":[1,1],"piece":"yr","color":0},
                    {"at":[3,1],"piece":"yr","color":1}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    assert!(game.moves().is_empty());
    assert_eq!(game.outcome(), Outcome::ONGOING);
    let result = game.search(2, 10_000, 1000).unwrap();
    assert_eq!(result.outcome, Outcome::ONGOING);
    assert!(result.best_move.is_none());
}

#[cfg(any(feature = "nitesashishogi", feature = "volleyball"))]
#[test]
fn skipped_reorders_reach_the_same_position_in_the_other_order() {
    let mut seed = 0x2545f4914f6cdd1du64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut skipped = 0;
    for _ in 0..40 {
        let mut game = CompiledGame::start();
        for _ in 0..60 {
            if game.outcome() != Outcome::ONGOING {
                break;
            }
            let moves = game.moves();
            let before = game.clone();
            let x = moves[random(moves.len())];
            game.push(x);
            if game.outcome() == Outcome::ONGOING && SearchGame::turn_previous(&game).is_some() {
                for y in game.moves() {
                    if !SearchGame::reorders_turn(&game, y) {
                        continue;
                    }
                    skipped += 1;
                    let mut swapped = before.clone();
                    assert!(swapped.moves().contains(&y), "{y:?} before {x:?}");
                    swapped.push(y);
                    assert!(swapped.moves().contains(&x), "{x:?} after {y:?}");
                    swapped.push(x);
                    let mut direct = game.clone();
                    direct.push(y);
                    assert_eq!(swapped.current().cells, direct.current().cells);
                    assert_eq!(swapped.current().hands, direct.current().hands);
                    assert_eq!(swapped.current().side, direct.current().side);
                    assert_eq!(
                        SearchGame::position_key(&swapped),
                        SearchGame::position_key(&direct)
                    );
                    assert!(!SearchGame::reorders_turn(
                        &{
                            let mut g = before.clone();
                            g.push(y);
                            g
                        },
                        x
                    ));
                }
            }
        }
    }
    assert!(skipped > 1000, "{skipped}");
}

#[cfg(feature = "volleyball")]
#[test]
fn a_side_without_a_third_mover_loses() {
    let mut game = CompiledGame::parse(
        &json!({
            "schemaVersion": 3, "ruleId": Selected::ID,
            "position": {
                "sideToMove":0, "state":{"phase":0}, "hands":[{},{}],
                "pieces":[
                    {"at":[9,9],"piece":"ah","color":0},
                    {"at":[1,9],"piece":"ae","color":0},
                    {"at":[5,1],"piece":"ah","color":1},
                    {"at":[4,1],"piece":"ae","color":1},
                    {"at":[6,1],"piece":"ae","color":1}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    game.play(mv([1, 9], [1, 8])).unwrap();
    assert_eq!(game.outcome(), Outcome::ONGOING);
    game.play(mv([9, 9], [8, 8])).unwrap();
    assert!(game.moves().is_empty());
    assert_eq!(game.outcome(), Outcome::win(1));
    game.pop();
    game.pop();
    // Every turn of two actions runs out of movers, so the search sees the loss.
    let result = game.search(3, 10_000, 100_000).unwrap();
    assert!(result.score <= -MATE + 3, "{}", result.score);
}

/// Depth 1 is only trusted for the depth-1 fallback when at most one action of
/// the turn follows; quiescence plays that one in full.
#[cfg(any(feature = "nitesashishogi", feature = "volleyball"))]
#[test]
fn depth_one_ends_mid_turn_only_before_the_last_two_actions() {
    let mut game = CompiledGame::start();
    let mut mid_turn = Vec::new();
    for _ in 0..12 {
        mid_turn.push(SearchGame::depth_one_ends_mid_turn(&game));
        let mv = game.moves()[0];
        game.push(mv);
    }
    if cfg!(feature = "volleyball") {
        assert_eq!(mid_turn, [true, false, false].repeat(4));
    } else {
        assert_eq!(mid_turn, [false; 12]);
    }
}
