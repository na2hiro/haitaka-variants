use super::super::compact::{KING, SQUARES, tables};
use super::*;
use std::collections::BTreeSet;

type Game = ClassicalGame<Gorimuchu>;

/// Files 1 to 9 from rank 1 down, pieces a..n as in the wire format, side 0 in
/// capitals, then both hands.
fn parse_text(side: u8, text: &str) -> Position<Gorimuchu> {
    let (cells, hands) = text.trim_end_matches(']').split_once('[').unwrap();
    let id = |c: char| format!("a{}", c.to_ascii_lowercase());
    let color = |c: char| u8::from(c.is_ascii_lowercase());
    let mut pieces = Vec::new();
    for (file, row) in cells.split('/').enumerate() {
        let mut rank = 1;
        for c in row.chars() {
            if let Some(n) = c.to_digit(10) {
                rank += n as u16;
            } else {
                let at = [file as u16 + 1, rank];
                pieces.push(ClassicalPiece::make(at, &id(c), color(c), None));
                rank += 1;
            }
        }
    }
    let mut in_hand: [BTreeMap<String, u16>; 2] = Default::default();
    for c in hands.chars() {
        *in_hand[usize::from(color(c))].entry(id(c)).or_default() += 1;
    }
    Position::from_wire(&WirePosition {
        side_to_move: side,
        pieces,
        hands: in_hand,
        state: ClassicalState {},
    })
    .unwrap()
}

/// `from-to`, `from-to+` or `x*to`, then `!` if it wins.
fn describe(game: &FogGame, mv: FogMove) -> String {
    let idx = |at| Position::<Gorimuchu>::idx(at);
    let to = idx(mv.destination());
    let mut text = match mv {
        ClassicalMove::Drop { piece, .. } => {
            let id = Gorimuchu::PIECES[usize::from(piece.id.0)].id;
            format!("{}*{to}", &id[1..])
        }
        ClassicalMove::Move {
            from, promotion, ..
        } => format!("{}-{to}{}", idx(from), if promotion { "+" } else { "" }),
        _ => unreachable!(),
    };
    let mover = game.side_to_move();
    let mut next = game.clone();
    next.play(mv).unwrap();
    match next.outcome().winner {
        Some(winner) if winner == mover => text.push('!'),
        Some(_) => text.push('?'),
        None => {}
    }
    text
}

/// Sight, legal moves and winning moves as Shogitter's own core has them.
/// `GORIMUCHU_POSITIONS` names a larger file to check instead.
#[test]
fn positions_match_shogitter() {
    let text = match std::env::var("GORIMUCHU_POSITIONS") {
        Ok(path) => std::fs::read_to_string(path).unwrap(),
        Err(_) => {
            include_str!("../../../../tests/fixtures/gorimuchu/shogitter-positions.txt").into()
        }
    };
    let (mut checked, mut wins, mut mates) = (0, 0, 0);
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let mut words = line.split(' ');
        let side = words.next().unwrap().parse().unwrap();
        let position = parse_text(side, words.next().unwrap());
        let game = FogGame::from_position(&position);
        let seen: u128 = words
            .next()
            .unwrap()
            .split(',')
            .map(|at| 1u128 << at.parse::<u32>().unwrap())
            .sum();
        assert_eq!(game.view(side).seen, seen, "{line}");
        let expected: BTreeSet<String> = words.map(str::to_string).collect();
        let moves: BTreeSet<_> = game
            .moves()
            .into_iter()
            .map(|mv| describe(&game, mv))
            .collect();
        assert_eq!(moves, expected, "{line}");
        wins += expected.iter().filter(|m| m.ends_with('!')).count();
        mates += expected
            .iter()
            .filter(|m| m.ends_with('!') && m.contains('*'))
            .count();
        // The generic rule used by the JSON protocol agrees.
        let generic = Game::root(position);
        let moves: BTreeSet<_> = generic.moves().into_iter().collect();
        let ours: BTreeSet<_> = game.moves().into_iter().collect();
        let difference: Vec<_> = moves.symmetric_difference(&ours).collect();
        assert!(difference.is_empty(), "{line} {difference:?}");
        for mv in moves {
            let (mut a, mut b) = (generic.clone(), game.clone());
            a.play(mv).unwrap();
            b.play(mv).unwrap();
            assert_eq!(a.outcome(), b.outcome(), "{line} {mv:?}");
        }
        checked += 1;
    }
    assert!(
        checked >= 60 && wins >= 60 && mates >= 5,
        "{checked} {wins} {mates}"
    );
}

/// Search moves are the legal moves without pointless refusals to promote.
#[test]
fn staged_moves_are_the_useful_moves() {
    let t = tables();
    let mut seed = 0;
    for _ in 0..30 {
        let mut game = FogGame::start();
        for _ in 0..150 {
            let board = game.board().clone();
            let (mut all, mut staged) = (Vec::new(), Vec::new());
            board.all_moves(t, &mut all);
            board.tactical(t, &mut staged);
            let tactical = staged.len();
            board.quiet(t, &mut staged);
            let key = |m: &(i32, compact::Step)| (m.1.from, m.1.to, m.1.code);
            let all: BTreeSet<_> = all.iter().map(key).collect();
            let useful: BTreeSet<_> = all
                .iter()
                .copied()
                .filter(|&(from, to, code)| {
                    let kind = code >> 1;
                    let refused = usize::from(from) < SQUARES
                        && board.cells[usize::from(from)] == code + 1
                        && all.contains(&(from, to, code + 16));
                    !(refused && matches!(kind, 0 | 4 | 5))
                })
                .collect();
            assert_eq!(staged.len(), useful.len());
            assert_eq!(staged.iter().map(key).collect::<BTreeSet<_>>(), useful);
            for (_, step) in &staged[..tactical] {
                let quiet =
                    board.cells[usize::from(step.to)] == 0 && board.source(*step) == step.code + 1;
                assert!(!quiet);
            }
            for color in 0..2 {
                let king = usize::from(board.kings[color]);
                let hit = (0..SQUARES).any(|at| {
                    board.occupied[color ^ 1] >> at & 1 != 0 && board.reach(t, at) >> king & 1 != 0
                });
                assert_eq!(board.checked(t, color), hit);
                assert!(board.looks_like(&board.view(t, color)));
            }
            seed += 1;
            let Some(choice) = random_choice(&game, seed) else {
                break;
            };
            game.play(choice.mv).unwrap();
        }
    }
    assert_eq!(usize::from(Gorimuchu::PIECES[KING].royal), 1);
}

const QUICK: FogParams = FogParams {
    particles: 128,
    samples: 32,
    least: 4,
    width: 12,
    ..FogParams::DEFAULT
};
const LIMITS: Limits = Limits {
    nodes: 3000,
    milliseconds: u32::MAX,
    depth: 20,
};

/// Whole games: every particle always looks like what the player saw, and
/// holds every piece of the game.
#[test]
fn beliefs_explain_every_view() {
    let policy = Policy::handcrafted();
    for seed in 0..4 {
        let mut game = FogGame::start();
        let mut players = [0, 1].map(|side| FogPlayer::new(&game, side, QUICK, seed));
        for _ in 0..160 {
            let side = game.side_to_move();
            let decision = players[usize::from(side)].search(LIMITS, Policy::handcrafted());
            assert!(decision.nodes <= LIMITS.nodes, "{}", decision.nodes);
            let choice = game.play_choice(&decision.ranking).unwrap();
            if game.outcome() != Outcome::ONGOING {
                break;
            }
            for color in 0..2 {
                let view = game.view(color);
                let player = &mut players[usize::from(color)];
                player.observe(&view, (color == side).then_some(choice), policy);
                for sample in player.belief.sample(16) {
                    let board = sample.board;
                    assert!(board.looks_like(&view));
                    assert_eq!(board.side, game.side_to_move());
                    let count = |b: &compact::Board| {
                        let mut n = [0; 8];
                        for &cell in b.cells.iter().filter(|&&c| c != 0) {
                            n[compact::Board::base(usize::from(cell) - 1)] += 1;
                        }
                        for hand in b.hands {
                            for (n, count) in n.iter_mut().zip(hand) {
                                *n += count;
                            }
                        }
                        n
                    };
                    assert_eq!(count(&board), [18, 4, 4, 4, 2, 2, 4, 2]);
                }
            }
        }
    }
}

/// A position-independent sum per row stands in for a network.
struct Sum(nnue::FeatureLayout<Gorimuchu>);
impl nnue::Network<Gorimuchu> for Sum {
    type Accumulator = i64;
    fn layout(&self) -> &nnue::FeatureLayout<Gorimuchu> {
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

/// Rows written for training, rows of the generic evaluation, and rows kept
/// up to date by the search are the same.
#[test]
fn network_input_is_the_same_everywhere() {
    use super::super::compact_net::NetworkEval;
    use super::search::Evaluator;
    let model = Sum(nnue::FeatureLayout::new().unwrap());
    let rule = PhantomData;
    let eval = NetworkEval {
        model: &model,
        rule,
    };
    let t = tables();
    for seed in 0..10 {
        let mut generic = Game::start();
        let mut game = FogGame::start();
        for ply in 0..150 {
            let Some(choice) = random_choice(&game, seed * 1000 + ply) else {
                break;
            };
            let mut board = game.board().clone();
            let state = eval.root(&board);
            assert_eq!(
                eval.value(&state, &board),
                nnue::evaluate(&model, generic.current())
            );
            for side in 0..2 {
                let (mut rows, bucket) = net::input(&model.0, &board, side);
                let mut expected: Vec<_> = model.0.rows(generic.current(), side).collect();
                rows.sort();
                expected.sort();
                assert_eq!(rows, expected);
                assert_eq!(bucket, model.0.bucket(generic.current()));
            }
            let mut moves = Vec::new();
            board.all_moves(t, &mut moves);
            for (_, step) in moves {
                let (old, key) = (board.source(step), board.key);
                let captured = board.make(t, step);
                let next = eval.advance(&state, &board, step, old, captured);
                assert_eq!(
                    eval.value(&next, &board),
                    eval.value(&eval.root(&board), &board)
                );
                board.unmake(step, captured, old, key);
            }
            game.play(choice.mv).unwrap();
            generic.play(choice.mv).unwrap();
        }
    }
}

fn wire(game: &ClassicalGame<Gorimuchu>, side: u8) -> serde_json::Value {
    serde_json::from_str(&view_json(&game.to_json(), side).unwrap()).unwrap()
}

/// A session given only views plays like a player told of its own moves, and
/// following a game turn by turn gives what replaying it at once gives.
#[test]
fn sessions_follow_views() {
    use serde_json::json;
    let policy = Policy::handcrafted();
    let params = "particles=128,samples=32,least=4,width=12";
    for side in 0..2 {
        let mut game = FogGame::start();
        let mut generic = Game::start();
        let mut player = FogPlayer::new(&game, side, QUICK, 9);
        let mut views = vec![wire(&generic, side)];
        let mut session = FogSession::default();
        for ply in 0..60 + u64::from(side) {
            let own = game.side_to_move() == side;
            let choice = if own {
                let request = json!({"side":side,"views":views,"seed":9,"nodeBudget":2000,
                    "params":params})
                .to_string();
                let answer = session.search_json(&request, policy, None::<&Sum>).unwrap();
                let limits = Limits {
                    nodes: 2000,
                    ..LIMITS
                };
                let decision = player.search(limits, policy);
                let value: serde_json::Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(
                    value["ranking"].as_array().unwrap().len(),
                    decision.ranking.len()
                );
                assert_eq!(value["nodes"], decision.nodes);
                assert_eq!(
                    value["ranking"][0]["move"],
                    serde_json::to_value(decision.ranking[0].mv).unwrap()
                );
                game.play_choice(&decision.ranking).unwrap()
            } else {
                let choice = random_choice(&game, 77 + ply).unwrap();
                game.play(choice.mv).unwrap();
                choice
            };
            if game.outcome() != Outcome::ONGOING {
                break;
            }
            generic.play(choice.mv).unwrap();
            player.observe(&game.view(side), own.then_some(choice), policy);
            views.push(wire(&generic, side));
        }
        assert!(views.len() > 8);
        // Starting over in the middle changes nothing.
        if game.side_to_move() == side && game.outcome() == Outcome::ONGOING {
            let request = json!({"side":side,"views":views,"seed":9,"nodeBudget":2000,
                "params":params})
            .to_string();
            let again = FogSession::default().search_json(&request, policy, None::<&Sum>);
            assert_eq!(session.search_json(&request, policy, None::<&Sum>), again);
        }
        let bad = json!({"side":side ^ 1,"views":views,"nodeBudget":10}).to_string();
        assert!(session.search_json(&bad, policy, None::<&Sum>).is_err());
    }
}
