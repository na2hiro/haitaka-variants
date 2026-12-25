use super::search::{Evaluation, Material};
use super::*;

fn at(x: u16, y: u16) -> Square {
    geometry().index([x, y]).unwrap()
}

fn fixture(side: u8, pieces: &[([u16; 2], u8, u8)], hands: &[(u8, u8, u8)]) -> Game {
    let mut position = Position::empty(side);
    for &([x, y], seat, piece) in pieces {
        position.set(at(x, y), pack(seat, piece));
    }
    for &(seat, piece, count) in hands {
        position.set_hand(seat, piece, count);
    }
    position.checks = position.all_checks();
    Game::root(position)
}

#[test]
fn initial_moves_and_history_round_trip() {
    let mut game = Game::start();
    let start_moves = if CROSS { 30 } else { 9 };
    assert_eq!(game.moves().len(), start_moves);
    assert_eq!(game.perft(2), (start_moves * start_moves) as u64);
    for side in [0, 2, 1, 3] {
        assert_eq!(game.side_to_move(), side);
        let mv = game
            .moves()
            .into_iter()
            .find(|m| {
                m.from()
                    .is_some_and(|from| kind(game.position.cells[from as usize]) == PAWN)
            })
            .unwrap();
        game.play(mv).unwrap();
        let parsed = Game::parse(&game.to_json()).unwrap();
        assert_eq!(parsed.position_hash(), game.position_hash());
        assert_eq!(parsed.context_key(), game.context_key());
        assert_eq!(parsed.moves(), game.moves());
    }
}

#[test]
fn check_gives_the_turn_to_the_attacked_seat() {
    if CROSS {
        let mut game = fixture(
            0,
            &[
                ([14, 27], 0, KING),
                ([14, 1], 1, KING),
                ([27, 14], 2, KING),
                ([1, 14], 3, KING),
                ([12, 10], 0, 5),
            ],
            &[],
        );
        game.play(Move::board(at(12, 10), at(14, 10), false))
            .unwrap();
        assert_eq!(game.side_to_move(), 1);
        game.play(Move::board(at(14, 1), at(15, 1), false)).unwrap();
        assert_eq!(game.side_to_move(), 3);
    } else {
        let mut game = fixture(
            0,
            &[
                ([5, 9], 0, KING),
                ([5, 1], 1, KING),
                ([9, 6], 2, KING),
                ([1, 5], 3, KING),
                ([4, 4], 0, 5),
                ([1, 2], 3, PAWN),
            ],
            &[],
        );
        game.play(Move::board(at(4, 4), at(4, 5), false)).unwrap();
        assert_eq!(game.side_to_move(), 3);
        assert!(game.position.attacked(3));
    }
}

#[test]
fn mate_flips_the_king_and_applies_the_rule_specific_ending() {
    let (mut game, mating_move, victim, flipped) = if CROSS {
        (
            fixture(
                0,
                &[
                    ([14, 27], 0, KING),
                    ([10, 1], 1, KING),
                    ([27, 14], 2, KING),
                    ([1, 14], 3, KING),
                    ([11, 1], 1, PAWN),
                    ([12, 2], 0, 6),
                    ([11, 3], 0, 5),
                    ([15, 10], 0, 5),
                ],
                &[],
            ),
            Move::board(at(15, 10), at(10, 10), false),
            1,
            at(10, 1),
        )
    } else {
        (
            fixture(
                0,
                &[
                    ([5, 9], 0, KING),
                    ([5, 1], 1, KING),
                    ([9, 5], 2, KING),
                    ([1, 1], 3, KING),
                    ([2, 1], 3, PAWN),
                    ([3, 2], 0, 6),
                    ([2, 3], 0, 5),
                    ([6, 6], 0, 5),
                ],
                &[],
            ),
            Move::board(at(6, 6), at(1, 6), false),
            3,
            at(1, 1),
        )
    };
    game.play(mating_move).unwrap();
    assert_eq!(game.position.cells[flipped as usize], pack(victim, GHOST));
    assert_eq!(
        game.outcome(),
        if FIRST_MATE {
            Outcome::win(0)
        } else {
            Outcome::ONGOING
        }
    );
    assert_eq!(game.position.playing() & seat_bit(victim) != 0, GHOSTS);
    if FIRST_MATE {
        assert_eq!(game.outcome_json()["winners"], serde_json::json!([0, 1]));
        assert!(game.moves().is_empty());
    }
}

#[test]
fn drop_restrictions_follow_rotated_files_and_uraou_rules() {
    if CROSS {
        return;
    }
    let game = fixture(
        2,
        &[
            ([5, 9], 0, KING),
            ([5, 1], 1, KING),
            ([9, 5], 2, KING),
            ([1, 5], 3, GHOST),
            ([6, 6], 2, PAWN),
        ],
        &[(2, PAWN, 1)],
    );
    if FIRST_MATE {
        assert_eq!(game.outcome(), Outcome::win(0));
        return;
    }
    let moves = game.moves();
    assert!(moves.contains(&Move::drop(PAWN, at(4, 7))));
    assert!(!moves.contains(&Move::drop(PAWN, at(4, 6))));
    assert!(!moves.contains(&Move::drop(PAWN, at(2, 5))));
    assert!(!moves.contains(&Move::drop(PAWN, at(1, 7))));
}

#[test]
fn cross_cutouts_and_promotion_follow_all_four_directions() {
    if !CROSS {
        return;
    }
    for side in 0..4 {
        let mut game = fixture(
            side,
            &[
                ([14, 27], 0, KING),
                ([14, 1], 1, KING),
                ([27, 14], 2, KING),
                ([1, 14], 3, KING),
            ],
            &[(side, PAWN, 1), (side, 6, 1)],
        );
        let rotated = |x, y| geometry().rotated[side as usize][at(x, y) as usize];
        let border = rotated(14, 19);
        let outside = rotated(14, 18);
        let knight = rotated(21, 13);
        let dead = rotated(20, 11);
        game.position.set(border, pack(side, PAWN));
        game.position.set(knight, pack(side, 2));
        let moves = game.moves();
        assert!(moves.contains(&Move::board(border, outside, false)));
        assert!(moves.contains(&Move::board(border, outside, true)));
        assert!(moves.contains(&Move::board(knight, dead, true)));
        assert!(!moves.contains(&Move::board(knight, dead, false)));
        assert!(
            moves
                .iter()
                .all(|m| geometry().index(geometry().coords[m.to as usize]).is_some())
        );
    }
    assert!(geometry().index([9, 19]).is_none());
    assert!(
        fixture(0, &[([10, 19], 0, 5)], &[])
            .position
            .for_pseudo(0, false, |m| m.to == at(10, 27))
    );
}

fn slow_check(position: &Position, seat: u8) -> bool {
    position.kings[seat as usize]
        .into_iter()
        .take_while(|&at| at != OFF)
        .any(|king| slow_king_check(position, seat, king))
}
fn slow_king_check(position: &Position, seat: u8, king: Square) -> bool {
    for enemy in 0..4 {
        if enemy == seat
            || (FIRST_MATE && same_side(seat, enemy))
            || (!GHOSTS && position.dormant & seat_bit(enemy) != 0)
        {
            continue;
        }
        for square in squares(position.armies[enemy as usize]) {
            let attacks = geometry().attacks(position.cells[square], square as Square);
            if attacks.steps.contains(&king) {
                return true;
            }
            for ray in &attacks.rays {
                for &to in ray {
                    if to == king {
                        return true;
                    }
                    if position.cells[to as usize] != EMPTY {
                        break;
                    }
                }
            }
        }
    }
    false
}

#[test]
fn incremental_checks_and_undo_match_a_forward_attacks_reference() {
    use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
    let mut rng = StdRng::seed_from_u64(241);
    for _ in 0..4 {
        let mut game = Game::start();
        for _ in 0..100 {
            let moves = game.moves();
            let Some(&mv) = moves.choose(&mut rng) else {
                break;
            };
            let before = game.position.clone();
            let undo = game.position.push(mv).unwrap();
            for seat in 0..4 {
                assert_eq!(
                    game.position.checks & seat_bit(seat) != 0,
                    slow_check(&game.position, seat)
                );
            }
            game.position.pop(mv, undo);
            assert!(game.position == before);
            game.play(mv).unwrap();
        }
    }
}

#[test]
fn budgeted_search_returns_a_playable_move() {
    let game = Game::start();
    for budget in [1, 200, 5000] {
        let result = game.search(100, u32::MAX, budget).unwrap();
        assert!(result.states <= u64::from(budget));
        assert!(game.moves().contains(&result.best_move.unwrap()));
    }
}

#[test]
fn captured_royal_can_be_dropped_alongside_the_movers_original_king() {
    if FIRST_MATE {
        return;
    }
    let offset: u16 = if CROSS { 9 } else { 0 };
    let coord = |x, y| [x + offset, y + offset];
    let square = |x, y| at(x + offset, y + offset);
    let mut game = fixture(
        0,
        &[
            (coord(5, 8), 0, KING),
            (coord(5, 2), 1, KING),
            (coord(8, 5), 2, KING),
            (coord(2, 5), 3, KING),
            (coord(5, 3), 0, 5),
        ],
        &[],
    );
    game.play(Move::board(square(5, 3), square(5, 2), false))
        .unwrap();
    assert_eq!(game.position.hands[0][KING as usize], 1);
    assert_eq!(game.position.royals & seat_bit(1), 0);
    game.position.side = 0;
    game.play(Move::drop(KING, square(4, 7))).unwrap();
    assert_eq!(game.position.hands[0][KING as usize], 0);
    assert_eq!(
        game.position.kings[0]
            .iter()
            .filter(|&&square| square != OFF)
            .count(),
        2
    );
    let parsed = Position::from_wire(game.position.to_wire()).unwrap();
    assert!(parsed == game.position);
}

#[test]
fn excess_royals_are_rejected_without_panicking() {
    let pieces = (1..=5)
        .map(|y| PlacedPiece {
            at: [if CROSS { 14 } else { 5 }, y],
            color: 0,
            piece: "ah".into(),
        })
        .collect();
    let wire = WirePosition {
        side_to_move: 0,
        pieces,
        hands: Default::default(),
        state: RuleState {},
    };
    assert!(Position::from_wire(wire).is_err());
}

#[test]
fn pruned_searches_return_legal_moves_and_restore_the_position() {
    use crate::extended::{JsonPruning, put_kept_table, set_json_pruning};
    use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
    for spec in ["all,partial", "paranoid", "all,partial,paranoid"] {
        set_json_pruning(JsonPruning::parse(spec).unwrap());
        put_kept_table(None);
        let mut rng = StdRng::seed_from_u64(118);
        let mut game = Game::start();
        for ply in 0..60 {
            let legal = game.moves();
            let Some(&random) = legal.choose(&mut rng) else {
                break;
            };
            let result = game.search(6, u32::MAX, 1500).unwrap();
            let best = result.best_move.unwrap();
            assert!(legal.contains(&best), "{spec}");
            game.play(if ply % 2 == 0 { random } else { best }).unwrap();
        }
    }
    set_json_pruning(JsonPruning::default());
    put_kept_table(None);
}

#[test]
fn fourth_occurrence_is_a_draw() {
    let shift = if CROSS { 9 } else { 0 };
    let sq = |x: u16, y: u16| [x + shift, y + shift];
    let kings = [
        (0, sq(5, 9), sq(4, 9)),
        (2, sq(9, 5), sq(9, 4)),
        (1, sq(5, 1), sq(4, 1)),
        (3, sq(1, 5), sq(1, 4)),
    ];
    // True doubles gives a seat whose only piece is its king no turn.
    let hands = [0, 1, 2, 3].map(|seat| (seat, PAWN, 1));
    let mut game = fixture(0, &kings.map(|(seat, home, _)| (home, seat, KING)), &hands);
    for ply in 0..24 {
        assert_eq!(game.outcome(), Outcome::ONGOING, "ply {ply}");
        let (seat, home, away) = kings[ply % 4];
        assert_eq!(game.side_to_move(), seat);
        let (from, to) = if ply % 8 < 4 {
            (home, away)
        } else {
            (away, home)
        };
        if ply == 23 {
            // The search sees the repetition one ply ahead.
            let mut tree = game.tree(Material);
            assert!(tree.push_move(Move::board(at(from[0], from[1]), at(to[0], to[1]), false)));
            assert_eq!(tree.outcome(), Outcome::DRAW);
        }
        game.play(Move::board(at(from[0], from[1]), at(to[0], to[1]), false))
            .unwrap();
    }
    assert_eq!(game.outcome(), Outcome::DRAW);
    assert!(game.moves().is_empty());
    let parsed = Game::parse(&game.to_json()).unwrap();
    assert_eq!(parsed.outcome(), Outcome::DRAW);
}

#[test]
fn a_singles_seat_without_legal_moves_resigns() {
    if TEAMS {
        assert!(
            serde_json::from_str::<WireMove>(r#"{"kind":"resign","schemaVersion":3}"#)
                .unwrap()
                .internal(0)
                .is_err()
        );
        return;
    }
    use crate::extended::{JsonPruning, set_json_pruning};
    let shift = if CROSS { 9 } else { 0 };
    let sq = |x: u16, y: u16| [x + shift, y + shift];
    let mut game = fixture(
        0,
        &[
            (sq(1, 9 + shift), 0, KING),
            (sq(9, 5), 2, KING),
            (sq(5, 1), 1, KING),
            (sq(1, 1), 3, KING),
            (sq(2, 2), 2, 5),
            (sq(8, 8 + shift), 2, 5),
        ],
        &[],
    );
    assert!(game.moves().is_empty());
    for spec in ["none", "all,partial,paranoid"] {
        set_json_pruning(JsonPruning::parse(spec).unwrap());
        let result = game.search(3, u32::MAX, 10_000).unwrap();
        assert_eq!(result.best_move, Some(Move::RESIGN), "{spec}");
    }
    set_json_pruning(JsonPruning::default());
    let before = game.position.clone();
    let mut trial = before.clone();
    let undo = trial.push(Move::RESIGN).unwrap();
    trial.pop(Move::RESIGN, undo);
    assert!(trial == before);
    game.play(Move::RESIGN).unwrap();
    assert_eq!(game.position.royals, 0b1110);
    assert_eq!(game.side_to_move(), 2);
    assert_eq!(game.eliminated, [0]);
    assert!(game.to_json().contains(r#""kind":"resign""#));
    assert_eq!(
        Game::parse(&game.to_json()).unwrap().context_key(),
        game.context_key()
    );
}

#[test]
fn a_view_scores_the_position_for_a_seat_not_on_move() {
    if TEAMS {
        assert!(Game::start().other_view(|_| 0).is_none());
        return;
    }
    let shift = if CROSS { 9 } else { 0 };
    let sq = |x: u16, y: u16| [x + shift, y + shift];
    // South moves and can take East's undefended rook with its gold.
    let game = fixture(
        0,
        &[
            (sq(5, 9), 0, KING),
            (sq(9, 5), 2, KING),
            (sq(5, 1), 1, KING),
            (sq(1, 5), 3, KING),
            (sq(4, 5), 0, 6),
            (sq(4, 4), 2, 5),
        ],
        &[],
    );
    let on_move = game.search_view(0, 3000).unwrap();
    assert_eq!(on_move.score, game.search_view(0, 3000).unwrap().score);
    let east = game.search_view(2, 3000).unwrap().score;
    let north = game.search_view(1, 3000).unwrap().score;
    assert!(on_move.score > 0, "south {}", on_move.score);
    assert!(east < game.position.material[2], "east {east}");
    let still = Material.score(&game.position, 2);
    assert!(east < still - 500, "east {east}, static {still}");
    assert!(north < 0, "north {north}");
    for pick in 0..3 {
        assert_eq!(game.other_view(|n| pick % n), Some([1, 2, 3][pick]));
    }
}

#[test]
fn recommended_pruning_is_paranoid_in_singles_only() {
    let spec = crate::extended::JsonPruning::parse_for("recommended", Some(NAME)).unwrap();
    let expected = if TEAMS {
        "all,partial"
    } else {
        "all,partial,paranoid"
    };
    assert_eq!(spec, crate::extended::JsonPruning::parse(expected).unwrap());
}
