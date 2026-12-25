use super::super::compiled::Selected;
use super::*;

type Game = ClassicalGame<Selected>;

const GOAL_RULE: bool = Selected::NUMBERS.unwrap().goal_rule;

/// ① to ⑤, then the promoted ① to ⑤ of めだまがえる.
fn id(number: usize, promoted: bool) -> &'static str {
    Selected::PIECES[number - 1 + if promoted { RING } else { 0 }].id
}

fn game(side: u8, pieces: &[([u16; 2], usize, u8)]) -> Game {
    let wire = WirePosition {
        side_to_move: side,
        pieces: pieces
            .iter()
            .map(|&(at, number, color)| ClassicalPiece::make(at, id(number, false), color, None))
            .collect(),
        hands: Default::default(),
        state: ClassicalState::default(),
    };
    Game::root(Position::from_wire(&wire).unwrap())
}

fn mv(from: [u16; 2], to: [u16; 2], promotion: bool) -> ClassicalMove<Selected> {
    ClassicalMove::board(from, Path::one(to), promotion)
}

fn play(game: &mut Game, moves: &[([u16; 2], [u16; 2])]) {
    for &(from, to) in moves {
        assert_eq!(game.outcome(), Outcome::ONGOING);
        game.play(mv(from, to, false)).unwrap();
    }
}

#[cfg(feature = "kerorinmura")]
fn repeat(game: &mut Game, cycle: &[([u16; 2], [u16; 2])]) {
    for _ in 0..3 {
        play(game, cycle);
    }
}

/// The rules spelled out square by square.
fn reference_moves(position: &Position<Selected>) -> Vec<ClassicalMove<Selected>> {
    let last_rank = |color: u8| if color == 0 { 1 } else { 7 };
    let mut out = Vec::new();
    for (from, cell) in position.cells.iter().enumerate() {
        let Some(cell) = cell.filter(|c| c.color == position.side) else {
            continue;
        };
        let at = Position::<Selected>::at(from);
        if GOAL_RULE && at[1] == last_rank(cell.color) {
            continue;
        }
        for (dx, dy) in KING {
            let to = [
                at[0].wrapping_add_signed(*dx as i16),
                at[1].wrapping_add_signed(*dy as i16),
            ];
            if !(1..=7).contains(&to[0]) || !(1..=7).contains(&to[1]) {
                continue;
            }
            if GOAL_RULE && to[1] == 4 && to[0] % 2 == 1 {
                continue;
            }
            match position.cells[Position::<Selected>::idx(to)] {
                None => out.push(mv(at, to, false)),
                Some(victim) => {
                    let number = |c: Cell| usize::from(c.piece.0) % 5 + 1;
                    let beats = if number(cell) == 1 {
                        5
                    } else {
                        number(cell) - 1
                    };
                    if victim.color != cell.color
                        && number(victim) == beats
                        && !(GOAL_RULE && to[1] == last_rank(victim.color))
                    {
                        out.push(mv(at, to, false));
                        if !GOAL_RULE && cell.piece.0 < 5 {
                            out.push(mv(at, to, true));
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out
}

#[test]
fn random_games_match_the_spelled_out_rules() {
    use rand::{Rng, SeedableRng, rngs::StdRng, seq::IndexedRandom};
    let mut rng = StdRng::seed_from_u64(120);
    let mut finished = 0;
    for _ in 0..300 {
        let mut game = Game::start();
        for _ in 0..200 {
            let moves = game.moves();
            if game.outcome() != Outcome::ONGOING {
                assert!(moves.is_empty());
                finished += 1;
                break;
            }
            assert_eq!(moves, reference_moves(game.current()));
            // Also checks the generated captures and goals against `moves`.
            let tactical = SearchGame::tactical_moves(&game, &mut || false).unwrap();
            // A threat is a reply that ends the game, had the turn passed.
            let threatened = game.current().number_threatened(game.side());
            let mut passed = Game::root(game.current().clone());
            passed.history[0].side ^= 1;
            let wins = passed.moves().into_iter().any(|m| {
                let next = passed.current().classical_apply(m);
                next.number_outcome() == Outcome::win(passed.side())
                    && (next.occupied[game.side() as usize].count() == DEFEATED
                        || m.destination()[1] == if passed.side() == 0 { 1 } else { 7 })
            });
            assert!(!threatened || wins);
            // Random walkers seldom finish: take most captures and goals.
            let mv = if rng.random_bool(0.7) {
                tactical.choose(&mut rng)
            } else {
                None
            };
            let mv = mv.or_else(|| moves.choose(&mut rng)).unwrap();
            game.play(*mv).unwrap();
        }
    }
    assert!(finished > 200);
}

#[test]
fn start_position_and_nnue_rows() {
    let mut start = Game::start();
    assert_eq!(start.current().to_wire().pieces.len(), 10);
    assert_eq!(
        [start.perft(1), start.perft(2)],
        if GOAL_RULE { [17, 289] } else { [32, 1024] }
    );
    assert_eq!(
        Game::parse(&start.to_json()).unwrap().position_hash(),
        start.position_hash()
    );
    // The setup is its own half-turn, so only the move counts.
    assert_eq!(start.current().number_evaluate(), TEMPO);
    let layout = nnue::FeatureLayout::<Selected>::new().unwrap();
    let rows = |side| layout.rows(start.current(), side).collect::<Vec<_>>();
    let (mut black, mut white) = (rows(0), rows(1));
    assert_eq!(black.len(), 10);
    black.sort();
    white.sort();
    assert_eq!(black, white);
}

#[test]
fn numbers_capture_in_a_ring() {
    for hunter in 1..=5 {
        for victim in 1..=5 {
            let other = |n: usize| n % 5 + 1;
            let game = game(
                0,
                &[
                    ([4, 6], hunter, 0),
                    ([2, 6], other(hunter), 0),
                    ([6, 6], other(other(hunter)), 0),
                    ([4, 5], victim, 1),
                    ([2, 2], other(victim), 1),
                    ([6, 2], other(other(victim)), 1),
                    ([7, 2], other(other(other(victim))), 1),
                ],
            );
            let captures = hunter == if victim == 5 { 1 } else { victim + 1 };
            assert_eq!(
                game.moves().contains(&mv([4, 6], [4, 5], false)),
                captures,
                "{hunter} takes {victim}"
            );
            // Only めだまがえる promotes, and only with a capture.
            assert_eq!(
                game.moves().iter().filter(|m| m.promotes()).count(),
                usize::from(captures && !GOAL_RULE)
            );
        }
    }
}

#[test]
fn third_capture_wins() {
    let mut game = game(
        1,
        &[
            ([4, 6], 1, 0),
            ([2, 6], 2, 0),
            ([6, 6], 3, 0),
            ([4, 5], 2, 1),
            ([2, 2], 3, 1),
            ([6, 2], 4, 1),
            ([7, 2], 1, 1),
        ],
    );
    assert!(game.current().number_threatened(0));
    assert!(!game.current().number_threatened(1));
    let found = game.search(4, 10_000, 10_000).unwrap();
    assert_eq!(found.best_move.unwrap().destination(), [4, 6]);
    play(&mut game, &[([4, 5], [4, 6])]);
    assert_eq!(game.outcome(), Outcome::win(1));
    assert!(game.moves().is_empty());
}

#[test]
fn rejects_malformed_positions() {
    let parse = |pieces: serde_json::Value| {
        Game::parse(
            &serde_json::json!({
                "schemaVersion": 3, "ruleId": Selected::ID,
                "position": {"sideToMove": 0, "pieces": pieces, "hands": [{}, {}], "state": {}}
            })
            .to_string(),
        )
        .map(|_| ())
    };
    let piece = |at: [u16; 2]| serde_json::json!({"at": at, "piece": id(1, false), "color": 0});
    assert!(parse(serde_json::json!([piece([2, 5])])).is_ok());
    assert!(parse(serde_json::json!([piece([2, 5]), piece([2, 6])])).is_err());
    assert_eq!(
        parse(serde_json::json!([piece([3, 4])])).is_err(),
        GOAL_RULE
    );
}

#[cfg(feature = "kerorinmura")]
mod goals {
    use super::*;

    #[test]
    fn a_goal_locks_and_three_win() {
        let mut game = game(
            0,
            &[
                ([1, 1], 1, 0),
                ([3, 1], 2, 0),
                ([5, 2], 3, 0),
                // ① is beside ②, which only the goal protects.
                ([2, 2], 3, 1),
                ([6, 6], 4, 1),
                ([7, 6], 5, 1),
            ],
        );
        assert!(game.current().number_threatened(1));
        assert!(game.moves().iter().all(|m| matches!(m,
            ClassicalMove::Move { from, .. } if *from == [5, 2])));
        play(&mut game, &[([5, 2], [5, 3])]);
        assert!(!game.moves().contains(&mv([2, 2], [3, 1], false)));
        play(&mut game, &[([6, 6], [6, 5]), ([5, 3], [5, 2])]);
        play(&mut game, &[([6, 5], [6, 6])]);
        let found = game.search(4, 10_000, 10_000).unwrap();
        assert_eq!(found.completed_depth, 1);
        assert!(found.score > MATE - 10);
        play(&mut game, &[([5, 2], [4, 1])]);
        assert_eq!(game.outcome(), Outcome::win(0));
    }

    /// The four-ply chase of Shogitter's sennichite tests.
    const CHASE: &[([u16; 2], [u16; 2])] = &[
        ([5, 5], [4, 4]),
        ([6, 4], [5, 3]),
        ([4, 4], [5, 5]),
        ([5, 3], [6, 4]),
    ];

    #[test]
    fn perpetual_attack_loses() {
        // The attacker completes the fourth position.
        let mut game = Game::start();
        play(
            &mut game,
            &[
                ([6, 7], [6, 6]),
                ([6, 1], [6, 2]),
                ([6, 6], [6, 5]),
                ([6, 2], [6, 3]),
                ([6, 5], [5, 5]),
                ([6, 3], [6, 4]),
            ],
        );
        repeat(&mut game, CHASE);
        assert_eq!(game.outcome(), Outcome::win(0));

        // The victim completes it.
        let mut game = Game::start();
        play(
            &mut game,
            &[
                ([6, 7], [6, 6]),
                ([6, 1], [6, 2]),
                ([6, 6], [6, 5]),
                ([6, 2], [5, 3]),
                ([6, 5], [5, 5]),
            ],
        );
        repeat(&mut game, &[CHASE[3], CHASE[0], CHASE[1], CHASE[2]]);
        assert_eq!(game.outcome(), Outcome::win(0));
    }

    #[test]
    fn repetition_without_an_escape_is_a_draw() {
        // The attacked piece walks into the attack itself.
        let mut game = Game::start();
        play(
            &mut game,
            &[
                ([6, 7], [6, 6]),
                ([6, 1], [6, 2]),
                ([6, 6], [5, 5]),
                ([6, 2], [5, 3]),
            ],
        );
        repeat(
            &mut game,
            &[
                ([5, 5], [6, 4]),
                ([5, 3], [4, 4]),
                ([6, 4], [5, 5]),
                ([4, 4], [5, 3]),
            ],
        );
        assert_eq!(game.outcome(), Outcome::DRAW);

        // The starting position counts as the first of the four.
        let mut game = Game::start();
        repeat(
            &mut game,
            &[
                ([4, 7], [4, 6]),
                ([4, 1], [4, 2]),
                ([4, 6], [4, 7]),
                ([4, 2], [4, 1]),
            ],
        );
        assert_eq!(game.outcome(), Outcome::DRAW);
    }
}

#[cfg(feature = "medamagaeru")]
mod two_all {
    use super::*;

    #[test]
    fn promotion_raises_the_number_by_one() {
        for number in 1..=5 {
            let piece = PieceId(number as u16 - 1);
            let promoted = Selected::PIECES[usize::from(piece.0)].promotion.unwrap();
            assert_eq!(usize::from(promoted.0) % RING, number % RING);
            assert_eq!(
                Selected::PIECES[usize::from(promoted.0)].base,
                usize::from(piece.0)
            );
        }
    }

    #[test]
    fn the_side_that_cannot_capture_loses() {
        // Numbers above five are promoted: 6 is a promoted ①.
        let judge = |black: [usize; 3], white: [usize; 3]| {
            let pieces = [(black, 0, 6), (white, 1, 2)]
                .into_iter()
                .flat_map(|(numbers, color, rank)| {
                    numbers.into_iter().enumerate().map(move |(i, n)| {
                        let id = id((n - 1) % 5 + 1, n > 5);
                        ClassicalPiece::make([2 * i as u16 + 2, rank], id, color, None)
                    })
                })
                .collect();
            let wire = WirePosition {
                side_to_move: 0,
                pieces,
                hands: Default::default(),
                state: ClassicalState::default(),
            };
            Game::root(Position::from_wire(&wire).unwrap()).outcome()
        };
        assert_eq!(judge([1, 2, 3], [1, 2, 3]), Outcome::ONGOING);
        assert_eq!(judge([1, 2, 3], [2, 3, 4]), Outcome::ONGOING);
        assert_eq!(judge([1, 2, 6], [3, 4, 8]), Outcome::win(1));
        assert_eq!(judge([3, 4, 8], [1, 2, 6]), Outcome::win(0));
        assert_eq!(judge([1, 3, 6], [1, 3, 6]), Outcome::DRAW);
    }

    /// Shogitter's two-all test games up to Black's second capture.
    fn before_two_all(promoted: bool) -> Game {
        let mut game = Game::start();
        for (from, to, promotion) in [
            ([6, 6], [6, 5], false),
            ([6, 2], [6, 3], false),
            ([6, 5], [6, 4], false),
            ([6, 3], [6, 4], true),
            ([3, 6], [3, 5], false),
            ([5, 2], [5, 3], false),
            ([3, 5], [3, 4], false),
            ([5, 3], [5, 4], false),
            ([3, 4], [3, 3], false),
            ([5, 4], [5, 5], false),
            ([3, 3], [3, 2], promoted),
            ([5, 5], [5, 6], false),
            ([2, 6], [2, 5], false),
            ([2, 2], [2, 3], false),
            ([2, 5], [3, 4], false),
            ([2, 3], [3, 3], false),
        ] {
            assert_eq!(game.outcome(), Outcome::ONGOING);
            game.play(mv(from, to, promotion)).unwrap();
        }
        game
    }

    #[test]
    fn two_all_games_from_shogitter() {
        for (first, second, outcome) in [
            (false, true, Outcome::DRAW),
            (false, false, Outcome::win(1)),
            (true, true, Outcome::win(0)),
        ] {
            let mut game = before_two_all(first);
            game.play(mv([3, 4], [3, 3], second)).unwrap();
            assert_eq!(game.outcome(), outcome);
        }
    }

    #[test]
    fn two_all_is_drawn_after_fifty_plies() {
        let mut game = before_two_all(true);
        play(&mut game, &[([3, 4], [3, 3])]);
        // White walks around the board with Black behind it.
        const PATH: [[u16; 2]; 27] = [
            [3, 3],
            [4, 2],
            [4, 1],
            [5, 1],
            [6, 1],
            [7, 2],
            [7, 3],
            [7, 4],
            [7, 5],
            [7, 6],
            [6, 7],
            [5, 7],
            [4, 7],
            [3, 7],
            [2, 7],
            [1, 6],
            [1, 5],
            [1, 4],
            [1, 3],
            [1, 2],
            [2, 1],
            [3, 1],
            [4, 1],
            [5, 1],
            [6, 1],
            [7, 2],
            [7, 3],
        ];
        for step in PATH.windows(3) {
            play(&mut game, &[(step[1], step[2]), (step[0], step[1])]);
        }
        assert_eq!(game.outcome(), Outcome::DRAW);
    }
}
