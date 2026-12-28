use super::super::compact::{KING, SQUARES, Step, tables};
use super::board::Action;
use super::search::{centipawns, utility};
use super::*;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::IndexedRandom};
use std::collections::BTreeSet;

type Game = ClassicalGame<RandomShogi>;

fn position(side: u8, pieces: &[([u16; 2], &str, u8)], hands: [&[(&str, u16)]; 2]) -> Game {
    Game::root(
        Position::from_wire(&WirePosition {
            side_to_move: side,
            pieces: pieces
                .iter()
                .map(|&(at, piece, color)| ClassicalPiece::make(at, piece, color, None))
                .collect(),
            hands: hands.map(|h| h.iter().map(|&(p, n)| (p.to_string(), n)).collect()),
            state: ClassicalState {},
        })
        .unwrap(),
    )
}

fn random_positions(seed: u64, games: usize, mut visit: impl FnMut(&Game, &mut StdRng)) {
    let mut rng = StdRng::seed_from_u64(seed);
    for _ in 0..games {
        let mut game = Game::start();
        for _ in 0..200 {
            if game.outcome() != Outcome::ONGOING {
                break;
            }
            visit(&game, &mut rng);
            let mv = *game.moves().choose(&mut rng).unwrap();
            game.play(mv).unwrap();
        }
    }
}

fn actions(board: &Board) -> Vec<Action> {
    let mut out = Vec::new();
    board.actions(tables(), &mut out);
    out.into_iter().map(|(action, _)| action).collect()
}

fn steps(board: &Board, action: Action) -> Vec<Step> {
    let t = tables();
    let reach = board.landings(t, action);
    (0..SQUARES)
        .filter(|to| reach >> to & 1 != 0)
        .map(|to| Step {
            from: action.from,
            to: to as u8,
            code: board.landed(t, action, to) as u8,
        })
        .collect()
}

/// The compact board agrees with the reference `Position` on every landing,
/// on the position after it, and on king threats; unmake restores it.
#[test]
fn board_matches_the_reference_position() {
    let t = tables();
    random_positions(5, 12, |game, _| {
        let mut board = Board::new(game.current());
        let legal = game.moves();
        let mut seen = BTreeSet::new();
        for action in actions(&board) {
            for step in steps(&board, action) {
                let from = usize::from(step.from);
                let to = Position::<RandomShogi>::at(usize::from(step.to));
                let mv = if from >= SQUARES {
                    ClassicalMove::drop(PieceId((from - SQUARES) as u16), to)
                } else {
                    ClassicalMove::board(
                        Position::<RandomShogi>::at(from),
                        Path::one(to),
                        step.code + 1 != board.cells[from],
                    )
                };
                seen.insert(mv);
                let before = board.clone();
                let old = board.cells.get(from).copied().unwrap_or(0);
                let captured = board.make(t, step);
                assert_eq!(board, Board::new(&game.current().classical_apply(mv)));
                board.unmake(step, captured, old, before.key);
                assert_eq!(board, before);
            }
        }
        assert_eq!(seen, legal.iter().copied().collect::<BTreeSet<_>>());

        for victim in 0..2u8 {
            let mut attacker = game.current().clone();
            attacker.side = victim ^ 1;
            let king = game.current().cells.iter().position(|c| {
                c.is_some_and(|c| c.color == victim && usize::from(c.piece.0) == KING)
            });
            let mut reach = BTreeMap::<[u16; 2], BTreeSet<[u16; 2]>>::new();
            for mv in attacker.classical_moves(usize::MAX, &mut || false).unwrap() {
                if let ClassicalMove::Move { from, .. } = mv {
                    reach.entry(from).or_default().insert(mv.destination());
                }
            }
            let expected = king.map_or(0, |king| {
                let king = Position::<RandomShogi>::at(king);
                let hits = reach.values().filter(|to| to.contains(&king));
                hits.map(|to| to.len()).min().unwrap_or(0)
            });
            assert_eq!(board.king_threat(t, usize::from(victim)), expected as u32);
        }
    });
}

#[test]
fn realizations_follow_the_choice() {
    // A pawn one step before the zone, a silver inside it, and hands.
    let game = position(
        0,
        &[
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([1, 4], "aa", 0),
            ([8, 3], "ad", 0),
            ([7, 2], "aa", 0),
            ([9, 3], "ab", 0),
        ],
        [&[("aa", 1), ("ac", 1)], &[]],
    );
    let count = |mv| game.realizations(mv).len();
    let mv = |from, to, p| ClassicalMove::board(from, Path::one(to), p);
    // The wish applies to every landing, inside or leaving the zone.
    for promotion in [false, true] {
        let all = game.realizations(mv([8, 3], [9, 2], promotion));
        assert_eq!(all.len(), 4); // 9-2, 8-2, 7-4, 9-4
        assert!(all.iter().all(|m| m.promotes() == promotion));
    }
    // A lance promotes on the last rank whatever the wish.
    let lance = game.realizations(mv([9, 3], [9, 2], false));
    assert_eq!(lance.len(), 2);
    assert_eq!(lance.iter().filter(|m| m.promotes()).count(), 1);
    assert_eq!(count(mv([1, 4], [1, 3], true)), 1);
    // Pawn drops avoid their own files (1 and 7), rank 1 and pieces.
    let pawn = game.realizations(ClassicalMove::drop(PieceId(0), [5, 5]));
    assert_eq!(pawn.len(), 7 * 8 - 3);
    // Knight drops avoid the first two ranks.
    assert_eq!(count(ClassicalMove::drop(PieceId(2), [5, 5])), 9 * 7 - 4);
}

#[test]
fn realizations_partition_the_legal_moves() {
    random_positions(9, 4, |game, _| {
        let board = Board::new(game.current());
        for action in actions(&board) {
            let steps = steps(&board, action);
            let from = usize::from(action.from);
            let choice = game
                .moves()
                .into_iter()
                .find(|mv| match *mv {
                    ClassicalMove::Move {
                        from: at,
                        promotion,
                        ..
                    } => {
                        from < SQUARES
                            && Position::<RandomShogi>::idx(at) == from
                            && promotion == action.promote
                    }
                    ClassicalMove::Drop { piece, .. } => {
                        from >= SQUARES && usize::from(piece.id.0) == from - SQUARES
                    }
                    _ => false,
                })
                .unwrap();
            let landed: BTreeSet<_> = game
                .realizations(choice)
                .into_iter()
                .map(|mv| {
                    let next = game.current().classical_apply(mv);
                    let to = Position::<RandomShogi>::idx(mv.destination());
                    (to, next.cells[to].unwrap().piece.0)
                })
                .collect();
            let expected: BTreeSet<_> = steps
                .iter()
                .map(|s| (usize::from(s.to), u16::from(s.code >> 1)))
                .collect();
            assert_eq!(landed, expected);
            assert_eq!(landed.len(), steps.len());
        }
    });
}

/// Full expectimax without sampling, selection or bounds.
fn exhaustive(board: &mut Board, state: i32, depth: u8) -> (f32, Action) {
    let t = tables();
    let mut best = (-1., Action::default());
    for action in actions(board) {
        let v = exhaustive_choice(board, state, action, depth);
        if v > best.0 {
            best = (v, action);
        }
    }
    let _ = t;
    best
}

fn exhaustive_choice(board: &mut Board, state: i32, action: Action, depth: u8) -> f32 {
    let t = tables();
    let steps = steps(board, action);
    let mut sum = 0.;
    for &step in &steps {
        let target = board.cells[usize::from(step.to)];
        if target != 0 && usize::from(target - 1) >> 1 == KING {
            sum += 1.;
            continue;
        }
        let old = board
            .cells
            .get(usize::from(step.from))
            .copied()
            .unwrap_or(0);
        let key = board.key;
        let captured = board.make(t, step);
        let next = Handcrafted.advance(&state, board, step, old, captured);
        assert_eq!(next, Handcrafted.root(board));
        sum -= if depth == 1 {
            Handcrafted.value(&next, board)
        } else {
            exhaustive(board, next, depth - 1).0
        };
        board.unmake(step, captured, old, key);
    }
    sum / steps.len() as f32
}

/// With selection and sampling opened up, the search is a plain expectimax.
#[test]
fn wide_search_equals_exhaustive_expectimax() {
    const WIDE: &str = "leaf_choices=99,scan=99,width=99,margin=9,root_margin=9,leaf_sample=81,\
        scan_sample=81,sample=81,root_sample=81,gain=2,loss=2";
    set_random_params(Some(RandomParams::parse(WIDE).unwrap()));
    let mut checked = 0;
    random_positions(21, 6, |game, rng| {
        if !rng.random_bool(0.03) {
            return;
        }
        checked += 1;
        let mut board = Board::new(game.current());
        let root = Handcrafted.root(&board);
        let (value, _) = exhaustive(&mut board, root, 2);
        let result = game.clone().search(2, u32::MAX, 0).unwrap();
        let found = if result.score.abs() >= MATE - 1 {
            result.score.signum() as f32
        } else {
            utility(result.score)
        };
        assert!((found - value).abs() < 0.01, "{found} {value}");
        // A certain win ends the search early.
        assert!(result.completed_depth == 2 || found == 1.);
    });
    set_random_params(None);
    assert!(checked > 5);
}

#[test]
fn takes_the_king_with_the_likelier_piece() {
    // The gold hits the king with 1 of 6 landings, the pawn with certainty.
    let game = position(
        0,
        &[
            ([5, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([5, 2], "aa", 0),
            ([4, 2], "ae", 0),
        ],
        [&[], &[]],
    );
    let result = game.clone().search(4, u32::MAX, 20_000).unwrap();
    let mv = result.best_move.unwrap();
    assert!(matches!(mv, ClassicalMove::Move { from: [5, 2], .. }));
    assert_eq!(result.score, MATE - 1);
    let mut game = game;
    game.play(mv).unwrap();
    assert_eq!(game.outcome(), Outcome::win(0));
    assert!(game.search(3, u32::MAX, 100).unwrap().best_move.is_none());
}

#[test]
fn searches_report_playable_moves_and_respect_the_budget() {
    random_positions(33, 3, |game, rng| {
        if !rng.random_bool(0.2) {
            return;
        }
        let result = game.clone().search(100, u32::MAX, 3_000).unwrap();
        assert!(result.states < 3_000 + 1_500, "{}", result.states);
        let mv = result.best_move.unwrap();
        assert!(game.moves().contains(&mv));
        assert!(game.realizations(mv).contains(&mv));
        let again = game.clone().search(100, u32::MAX, 3_000).unwrap();
        assert_eq!(
            (again.best_move, again.score),
            (result.best_move, result.score)
        );
    });
}

#[test]
fn scores_convert_to_results_and_back() {
    for cp in [-3000, -500, -4, 0, 100, 1200, 4000] {
        assert!((centipawns(utility(cp)) - cp).abs() <= 8, "{cp}");
    }
    assert!((utility(600) - 0.4621).abs() < 1e-3);
    assert_eq!(centipawns(1.), MATE - 1);
}

/// The incremental state plus threat rows equals the rows of the position.
#[test]
fn network_states_match_the_feature_rows() {
    use super::super::nnue::{self, FeatureLayout, Network};
    struct Sum(FeatureLayout<RandomShogi>);
    impl Network<RandomShogi> for Sum {
        type Accumulator = i64;
        fn layout(&self) -> &FeatureLayout<RandomShogi> {
            &self.0
        }
        fn empty(&self) -> i64 {
            0
        }
        fn update(&self, acc: &mut i64, row: u16, add: bool) {
            assert!(usize::from(row) < self.0.material.len());
            let value = (mix64(u64::from(row)) & 0xff) as i64 - 128;
            *acc += if add { value } else { -value };
        }
        fn evaluate(&self, acc: &[i64; 2], side: u8, bucket: usize) -> i32 {
            (acc[usize::from(side)] * 3 - acc[usize::from(side ^ 1)] + bucket as i64) as i32
        }
    }
    let model = Sum(FeatureLayout::new().unwrap());
    let eval = NetworkEval::<RandomShogi, _> {
        model: &model,
        rule: PhantomData,
    };
    let t = tables();
    random_positions(3, 6, |game, _| {
        let mut board = Board::new(game.current());
        let state = eval.root(&board);
        let expected = |board: &Board, position: &Position<RandomShogi>| {
            assert_eq!(*board, Board::new(position));
            utility(nnue::evaluate(&model, position))
        };
        assert_eq!(eval.value(&state, &board), expected(&board, game.current()));
        let action = actions(&board)[0];
        for step in steps(&board, action) {
            let old = board
                .cells
                .get(usize::from(step.from))
                .copied()
                .unwrap_or(0);
            let key = board.key;
            let captured = board.make(t, step);
            let next = eval.advance(&state, &board, step, old, captured);
            assert_eq!(next, eval.root(&board));
            board.unmake(step, captured, old, key);
        }
    });
}

/// `position` from and to the notation of `shogitter-outcomes.txt`.
fn parse_text(side: u8, text: &str) -> Game {
    let (board, hands) = text.trim_end_matches(['!', ']']).split_once('[').unwrap();
    let mut pieces = Vec::new();
    for (file, column) in board.split('/').enumerate() {
        let mut rank = 1;
        for c in column.chars() {
            if let Some(skip) = c.to_digit(10) {
                rank += skip as u16;
                continue;
            }
            let color = u8::from(c.is_lowercase());
            pieces.push((
                [file as u16 + 1, rank],
                format!("a{}", c.to_ascii_lowercase()),
                color,
            ));
            rank += 1;
        }
    }
    let count = |c: char| hands.matches(c).count() as u16;
    let hand = |upper: bool| -> Vec<(String, u16)> {
        ('a'..='g')
            .map(|c| {
                (
                    format!("a{c}"),
                    count(if upper { c.to_ascii_uppercase() } else { c }),
                )
            })
            .filter(|h| h.1 != 0)
            .collect()
    };
    let hands = [hand(true), hand(false)];
    let pieces: Vec<_> = pieces
        .iter()
        .map(|(at, p, c)| (*at, p.as_str(), *c))
        .collect();
    let hands: [Vec<_>; 2] = hands
        .each_ref()
        .map(|h| h.iter().map(|(p, n)| (p.as_str(), *n)).collect());
    position(side, &pieces, [&hands[0], &hands[1]])
}

fn to_text(game: &Game) -> String {
    let letter = |piece: u16, color: u8| {
        let c = RandomShogi::PIECES[usize::from(piece)]
            .id
            .chars()
            .last()
            .unwrap();
        if color == 0 {
            c.to_ascii_uppercase()
        } else {
            c
        }
    };
    let position = game.current();
    let mut text = String::new();
    for file in 1..=9 {
        let mut empty = 0;
        for rank in 1..=9 {
            match position.cells[Position::<RandomShogi>::idx([file, rank])] {
                None => empty += 1,
                Some(cell) => {
                    if empty != 0 {
                        text += &empty.to_string();
                    }
                    empty = 0;
                    text.push(letter(cell.piece.0, cell.color));
                }
            }
        }
        if empty != 0 {
            text += &empty.to_string();
        }
        text.push(if file == 9 { '[' } else { '/' });
    }
    for color in 0..2 {
        let mut hand: Vec<_> = (0..7)
            .flat_map(|kind| {
                let count = position.hands.count(color, PieceId(kind));
                (0..count).map(move |_| letter(kind, color))
            })
            .collect();
        hand.sort();
        text.extend(hand);
    }
    text.push(']');
    if game.outcome() != Outcome::ONGOING {
        text.push('!');
    }
    text
}

/// A choice lands exactly where Shogitter's own implementation lets it.
/// `RANDOM_SHOGI_OUTCOMES` names a larger file to check instead.
#[test]
fn outcomes_match_shogitter() {
    let text = match std::env::var("RANDOM_SHOGI_OUTCOMES") {
        Ok(path) => std::fs::read_to_string(path).unwrap(),
        Err(_) => {
            include_str!("../../../../tests/fixtures/random-shogi/shogitter-outcomes.txt").into()
        }
    };
    let mut checked = 0;
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let mut words = line.split(' ');
        let side = words.next().unwrap().parse().unwrap();
        let game = parse_text(side, words.next().unwrap());
        let command = words.next().unwrap();
        let promote = command.ends_with('+');
        let digits: Vec<_> = command.chars().filter_map(|c| c.to_digit(10)).collect();
        let choice = if let [file, rank] = digits[..] {
            let from = [file as u16, rank as u16];
            let to = game.moves().into_iter().find_map(|mv| match mv {
                ClassicalMove::Move { from: at, .. } if at == from => Some(mv.destination()),
                _ => None,
            });
            ClassicalMove::board(from, Path::one(to.unwrap()), promote)
        } else {
            let kind = RandomShogi::PIECES
                .iter()
                .position(|p| p.id.ends_with(command));
            ClassicalMove::drop(PieceId(kind.unwrap() as u16), [5, 5])
        };
        let outcomes: BTreeSet<_> = game
            .realizations(choice)
            .into_iter()
            .map(|mv| {
                let mut game = game.clone();
                game.play(mv).unwrap();
                to_text(&game)
            })
            .collect();
        // Shogitter keeps the captured king in hand once the game is over.
        let expected: BTreeSet<_> = words
            .map(|text| match text.split_once('[') {
                Some((board, hands)) if text.ends_with('!') => {
                    format!("{board}[{}", hands.replace(['h', 'H'], ""))
                }
                _ => text.into(),
            })
            .collect();
        assert_eq!(outcomes, expected, "{line}");
        checked += 1;
    }
    assert!(checked > 200, "{checked}");
}

/// Training starts from the handcrafted evaluation: that is what the starting
/// row values add up to.
#[test]
fn initial_rows_are_the_handcrafted_evaluation() {
    let layout = super::super::nnue::FeatureLayout::<RandomShogi>::new().unwrap();
    random_positions(5, 6, |game, _| {
        let board = Board::new(game.current());
        let sum = |side: u8| -> i32 {
            layout
                .rows(game.current(), side)
                .map(|row| layout.material[usize::from(row)])
                .sum()
        };
        let score = (sum(board.side) - sum(board.side ^ 1)) / 2;
        let value = Handcrafted.value(&Handcrafted.root(&board), &board);
        assert_eq!(utility(score), value);
    });
}
