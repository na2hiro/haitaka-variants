use super::*;
use crate::extended::{JsonPruning, put_kept_table, set_json_pruning};
use rand::{Rng, SeedableRng, rngs::StdRng, seq::IndexedRandom};

fn at(x: u16, y: u16) -> u8 {
    index([x, y]).unwrap()
}

/// `(square, seat, number)`, all unpromoted.
fn fixture(side: u8, pieces: &[([u16; 2], u8, u8)], state: serde_json::Value) -> Game {
    let pieces: Vec<_> = pieces
        .iter()
        .map(|&(at, color, number)| {
            serde_json::json!({"at": at, "color": color, "piece": PIECES[usize::from(number) - 1]})
        })
        .collect();
    Game::parse(
        &serde_json::json!({"schemaVersion": 3, "ruleId": RULE_ID, "pending": null, "position": {
            "sideToMove": side, "pieces": pieces, "hands": [{}, {}, {}, {}], "state": state,
        }})
        .to_string(),
    )
    .unwrap()
}

fn step(game: &mut Game, from: [u16; 2], to: [u16; 2]) {
    game.play(Move::board(at(from[0], from[1]), at(to[0], to[1]), false))
        .unwrap();
}

/// Three pieces far from everyone else, for seats that only fill the table.
fn bystander(seat: u8, x: u16, y: u16, numbers: [u8; 3]) -> [([u16; 2], u8, u8); 3] {
    std::array::from_fn(|i| ([x, y + i as u16], seat, numbers[i]))
}

#[test]
fn the_start_position_matches_shogitter() {
    let game = Game::start();
    // Rule 122 `init.ban`, from file 1 to 9.
    for (square, seat, piece) in [
        ([1, 3], 3, "zr"),
        ([1, 4], 3, "zp"),
        ([1, 7], 3, "zq"),
        ([3, 1], 1, "zq"),
        ([7, 1], 1, "zr"),
        ([3, 9], 0, "zr"),
        ([4, 9], 0, "zp"),
        ([9, 3], 2, "zq"),
        ([9, 7], 2, "zr"),
    ] {
        let cell = game.position.cells[index(square).unwrap() as usize];
        assert_eq!((color(cell), PIECES[kind(cell) as usize]), (seat, piece));
    }
    assert_eq!(game.position.occupied().count_ones(), 20);
    assert_eq!(game.moves().len(), 17);
    let mut game = game;
    for seat in [0, 2, 1, 3, 0] {
        assert_eq!(game.side_to_move(), seat);
        let mv = game.moves()[0];
        game.play(mv).unwrap();
    }
}

/// The incremental state against one rebuilt from JSON, and undo.
#[test]
fn incremental_state_round_trips_and_undoes() {
    let mut rng = StdRng::seed_from_u64(122);
    let mut ended = [0; 2];
    for _ in 0..40 {
        let mut game = Game::start();
        while game.outcome() == Outcome::ONGOING && game.played.len() < 400 {
            for mv in game.moves().into_iter().chain([Move::RESIGN]) {
                let mut trial = game.position.clone();
                let undo = trial.push(mv).unwrap();
                assert_eq!(
                    trial.is_level() && trial.live != 0,
                    trial.level && trial.live != 0
                );
                trial.pop(mv, undo);
                assert!(trial == game.position);
            }
            let captures: Vec<_> = game
                .moves()
                .into_iter()
                .filter(|&mv| game.position.capture_value(mv) != 0)
                .collect();
            let mv = if rng.random_bool(0.002) {
                Move::RESIGN
            } else if captures.is_empty() || rng.random_bool(0.5) {
                *game.moves().choose(&mut rng).unwrap()
            } else {
                *captures.choose(&mut rng).unwrap()
            };
            game.play(mv).unwrap();
            let rebuilt = Position::from_wire(game.position.to_wire()).unwrap();
            assert!(rebuilt.same_state(&game.position));
            assert_eq!(rebuilt.state_key(), game.position.state_key());
            assert_eq!(
                (
                    rebuilt.live,
                    rebuilt.level && rebuilt.live != 0,
                    rebuilt.drawn
                ),
                (
                    game.position.live,
                    game.position.level && game.position.live != 0,
                    game.position.drawn
                )
            );
        }
        ended[usize::from(game.outcome() != Outcome::ONGOING)] += 1;
        let parsed = Game::parse(&game.to_json()).unwrap();
        assert_eq!(parsed.context_key(), game.context_key());
        assert_eq!(parsed.outcome(), game.outcome());
        let total: f64 = (0..4).filter_map(|seat| game.placement(seat)).sum();
        assert!(game.outcome() == Outcome::ONGOING || (total - 2.).abs() < 1e-9);
    }
    assert!(ended[1] > 30, "{ended:?}");
}

#[test]
fn a_piece_captures_only_the_next_lower_number_and_may_promote() {
    let mut pieces = vec![
        ([5, 5], 0, 1),
        ([4, 4], 1, 5),
        ([5, 4], 1, 4),
        ([6, 4], 2, 2),
        ([4, 5], 0, 5),
        ([1, 9], 0, 3),
        ([9, 9], 1, 3),
        ([9, 1], 2, 3),
        ([9, 2], 2, 3),
    ];
    pieces.extend(bystander(3, 1, 1, [2, 3, 3]));
    let game = fixture(0, &pieces, serde_json::Value::Object(Default::default()));
    let from = at(5, 5);
    let to: Vec<_> = game
        .moves()
        .into_iter()
        .filter(|mv| mv.from() == from)
        .map(|mv| (coord(mv.to), mv.promotes()))
        .collect();
    // ⑤ at 4-4 falls to ①, with or without promotion; ④, ② and an own ⑤ block.
    assert!(to.contains(&([4, 4], true)) && to.contains(&([4, 4], false)));
    for blocked in [[5, 4], [6, 4], [4, 5]] {
        assert!(!to.iter().any(|&(to, _)| to == blocked));
    }
    assert_eq!(to.len(), 6);
    let mut game = game;
    game.play(Move::board(from, at(4, 4), true)).unwrap();
    let cell = game.position.cells[at(4, 4) as usize];
    assert_eq!((PIECES[kind(cell) as usize], number(cell)), ("zt", 1));
    // Seat 1 had three pieces: it leaves in fourth place.
    assert_eq!(game.position.status.ranks, [0, 4, 0, 0]);
    assert_eq!(game.position.occupied().count_ones(), 9);
}

#[test]
fn the_third_capture_wins_and_the_victim_may_leave_with_it() {
    let mut pieces = vec![
        ([5, 5], 0, 2),
        ([1, 9], 0, 3),
        ([2, 9], 0, 3),
        ([5, 4], 1, 1),
        ([9, 9], 1, 3),
        ([8, 9], 1, 3),
    ];
    pieces.extend(bystander(2, 9, 1, [1, 2, 3]));
    pieces.extend(bystander(3, 1, 1, [2, 3, 1]));
    let mut game = fixture(
        0,
        &pieces,
        serde_json::json!({"captures": [2, 0, 1, 0], "ranks": [null, null, null, null]}),
    );
    step(&mut game, [5, 5], [5, 4]);
    assert_eq!(game.position.status.ranks, [1, 4, 0, 0]);
    // The others play on for second place; the countdown starts for them.
    assert_eq!(game.outcome(), Outcome::ONGOING);
    assert_eq!(game.side_to_move(), 2);
    assert_eq!(game.position.status.moves_left, Some([25; 4]));
    assert_eq!(game.position.settled(0, Repetition::NONE), Some(MATE));
    assert_eq!(game.position.settled(2, Repetition::NONE), None);
    game.play(Move::RESIGN).unwrap();
    assert_eq!(game.outcome(), Outcome::win(0));
    assert_eq!(
        game.outcome_json()["ranks"],
        serde_json::json!([1, 4, 3, 2])
    );
    assert!(game.moves().is_empty());
}

#[test]
fn level_seats_that_cannot_capture_are_judged() {
    let state =
        |ranks: [Option<u8>; 4]| serde_json::json!({"captures": [0, 0, 0, 0], "ranks": ranks});
    // Two seats left: only seat 1 has prey, so it places higher.
    let mut two = bystander(0, 5, 5, [1, 3, 3]).to_vec();
    two.extend(bystander(1, 9, 1, [4, 4, 4]));
    let mut game = fixture(0, &two, state([None, None, Some(1), Some(4)]));
    step(&mut game, [5, 5], [6, 5]);
    assert_eq!(
        game.outcome_json()["ranks"],
        serde_json::json!([3, 2, 1, 4])
    );

    // Three seats that all eat nothing share the worst open rank.
    let mut three = bystander(0, 5, 5, [1, 1, 1]).to_vec();
    three.extend(bystander(1, 9, 1, [1, 1, 1]));
    three.extend(bystander(2, 1, 1, [1, 3, 3]));
    let mut game = fixture(0, &three, state([None, None, None, Some(4)]));
    step(&mut game, [5, 5], [6, 5]);
    assert_eq!(game.outcome(), Outcome::DRAW);
    assert_eq!(
        game.outcome_json()["ranks"],
        serde_json::json!([3, 3, 3, 4])
    );
    assert_eq!(game.placement(3), Some(0.));

    // Everyone still playing: a draw.
    three.extend(bystander(3, 1, 7, [1, 1, 3]));
    let mut game = fixture(0, &three, state([None; 4]));
    step(&mut game, [5, 5], [6, 5]);
    assert_eq!(game.outcome(), Outcome::DRAW);
    assert!(game.outcome_json()["ranks"].is_null());
    assert_eq!(game.placement(3), Some(0.5));
}

#[test]
fn the_countdown_ends_the_game_after_every_seat_used_its_moves() {
    let mut pieces = bystander(0, 5, 5, [1, 2, 2]).to_vec();
    pieces.extend(bystander(1, 9, 1, [2, 3, 3]));
    let mut game = fixture(
        0,
        &pieces,
        serde_json::json!({"captures": [0, 0, 0, 0], "ranks": [null, null, 1, 4], "movesLeft": [1, 1, 0, 0]}),
    );
    step(&mut game, [5, 5], [6, 5]);
    assert_eq!(game.outcome(), Outcome::ONGOING);
    step(&mut game, [9, 1], [8, 1]);
    assert_eq!(
        game.outcome_json()["ranks"],
        serde_json::json!([3, 3, 1, 4])
    );
}

#[test]
fn a_chaser_loses_the_fourfold_repetition_between_two_seats() {
    // Seat 0's ② next to seat 1's ①; everything else is out of the way.
    let pieces = [
        ([5, 6], 0, 2),
        ([1, 9], 0, 3),
        ([1, 8], 0, 3),
        ([1, 7], 0, 3),
        ([6, 4], 1, 1),
        ([9, 1], 1, 4),
        ([9, 2], 1, 4),
    ];
    let ranks = |hunter: [[u16; 2]; 2], victim: [[u16; 2]; 2]| {
        let state = serde_json::json!({"captures": [0, 0, 0, 0], "ranks": [null, null, 1, 4]});
        let mut game = fixture(0, &pieces, state);
        step(&mut game, [5, 6], hunter[0]);
        for ply in 0..12 {
            assert_eq!(game.outcome(), Outcome::ONGOING);
            let squares = if ply % 2 == 0 { victim } else { hunter };
            let turn = ply / 2 % 2;
            step(&mut game, squares[turn], squares[1 - turn]);
        }
        game.outcome_json()["ranks"].clone()
    };
    // Each move of the hunter attacks the piece that has just run away.
    let chased = ranks([[5, 5], [6, 6]], [[6, 4], [7, 5]]);
    assert_eq!(chased, serde_json::json!([3, 2, 1, 4]));
    // From 5-6 it attacks nothing, so both share the worse rank.
    let loose = ranks([[5, 5], [5, 6]], [[6, 4], [7, 4]]);
    assert_eq!(loose, serde_json::json!([3, 3, 1, 4]));
}

#[test]
fn pruned_searches_return_legal_moves_and_restore_the_position() {
    let mut rng = StdRng::seed_from_u64(7);
    for spec in ["none", "paranoid", "all,partial,paranoid"] {
        set_json_pruning(JsonPruning::parse(spec).unwrap());
        put_kept_table(None);
        let mut game = Game::start();
        for _ in 0..80 {
            if game.outcome() != Outcome::ONGOING {
                break;
            }
            let result = game.search(100, u32::MAX, 2_000).unwrap();
            let mv = result.best_move.unwrap();
            assert!(game.moves().contains(&mv), "{spec}");
            let legal = game.moves();
            game.play(if rng.random_bool(0.3) {
                *legal.choose(&mut rng).unwrap()
            } else {
                mv
            })
            .unwrap();
        }
    }
    set_json_pruning(JsonPruning::default());
}

#[test]
fn search_takes_the_winning_capture() {
    let mut pieces = vec![
        ([5, 5], 0, 2),
        ([1, 9], 0, 3),
        ([2, 9], 0, 3),
        ([5, 4], 1, 1),
        ([9, 9], 1, 3),
        ([8, 9], 1, 3),
        ([7, 9], 1, 3),
    ];
    pieces.extend(bystander(2, 9, 1, [1, 2, 3]));
    pieces.extend(bystander(3, 1, 1, [2, 3, 1]));
    let state = serde_json::json!({"captures": [2, 0, 0, 0], "ranks": [null, null, null, null]});
    let game = fixture(0, &pieces, state);
    for spec in ["none", "all,partial,paranoid"] {
        set_json_pruning(JsonPruning::parse(spec).unwrap());
        put_kept_table(None);
        let result = game.search(3, u32::MAX, 0).unwrap();
        assert_eq!(result.best_move.unwrap().to, at(5, 4));
        assert_eq!(result.score, MATE - 1);
    }
    set_json_pruning(JsonPruning::default());
}

/// The initial network weights are the handmade evaluation of the standings.
#[test]
fn material_rows_add_up_to_the_handmade_score() {
    let layout = nnue::FeatureLayout::new().unwrap();
    let mut rng = StdRng::seed_from_u64(9);
    let mut seen = [0; 5];
    for _ in 0..30 {
        let mut game = Game::start();
        while game.outcome() == Outcome::ONGOING && game.played.len() < 300 {
            let position = &game.position;
            for seat in (0..4).filter(|&seat| position.live & seat_bit(seat) != 0) {
                let sum: i32 = layout
                    .rows(position, seat)
                    .map(|row| layout.material[usize::from(row)])
                    .sum();
                assert!((sum / 2 - position.handmade_score(seat)).abs() <= 2);
            }
            assert!(layout.rows(position, 0).count() <= nnue::ROW_CAPACITY);
            assert!(layout.bucket(position) < 8);
            seen[position.live.count_ones() as usize] += 1;
            let moves = game.moves();
            let capture = moves
                .iter()
                .find(|&&mv| game.position.capture_value(mv) != 0);
            let mv = *capture.unwrap_or_else(|| moves.choose(&mut rng).unwrap());
            game.play(mv).unwrap();
        }
    }
    assert!(seen[2] > 100 && seen[3] > 100, "{seen:?}");
}

#[test]
fn recommended_pruning_is_paranoid_in_singles_only() {
    let spec = crate::extended::JsonPruning::parse_for("recommended", Some(NAME)).unwrap();
    let expected = "all,partial,paranoid";
    assert_eq!(spec, crate::extended::JsonPruning::parse(expected).unwrap());
}
