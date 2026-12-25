//! Four rotated perspectives over the same feature table.
use super::*;
use crate::extended::search::SearchResult;
use std::cell::Cell;

pub const WIDTH: usize = 256;
pub const ROW_CAPACITY: usize = 96;
const BUCKETS: usize = 8;
const BOARD_ROWS: usize = PIECES.len() * 4 * SQUARES;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureLayout {
    rule_id: u32,
    pub feature_hash: u32,
    pub material: Vec<i32>,
    max_pieces: usize,
    #[serde(skip)]
    hand_offsets: [usize; HAND_KINDS],
    #[serde(skip)]
    turn_offset: usize,
}

impl FeatureLayout {
    pub fn new() -> Result<Self, String> {
        let max_pieces = INVENTORY.iter().map(|&n| usize::from(n)).sum();
        let mut material_rows = Vec::new();
        let mut hash = 0x811c9dc5u32;
        let mut hash_bytes = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
            }
        };
        hash_bytes(b"FourPlayerPieceIds1");
        hash_bytes(&RULE_ID.to_le_bytes());
        for (piece, id) in PIECES.iter().enumerate() {
            hash_bytes(id.as_bytes());
            for role in 0..4 {
                material_rows.extend(std::iter::repeat_n(
                    feature_value(piece as u8, role),
                    SQUARES,
                ));
            }
        }
        let hand_offsets = std::array::from_fn(|piece| {
            let start = material_rows.len();
            let count = INVENTORY[piece];
            hash_bytes(&[count]);
            for role in 0..4 {
                material_rows.extend(std::iter::repeat_n(
                    feature_value(piece as u8, role),
                    usize::from(count),
                ));
            }
            start
        });
        let turn_offset = material_rows.len();
        material_rows.extend([0; 4]);
        if material_rows.len() > usize::from(u16::MAX) + 1 || max_pieces + 1 > ROW_CAPACITY {
            return Err("four-player NNUE layout exceeds feature capacity".into());
        }
        Ok(Self {
            rule_id: RULE_ID,
            feature_hash: hash,
            material: material_rows,
            max_pieces,
            hand_offsets,
            turn_offset,
        })
    }

    fn board_row(square: Square, cell: u8, perspective: u8) -> u16 {
        let inverse = [0, 1, 3, 2][perspective as usize];
        let oriented = geometry().rotated[inverse][square as usize] as usize;
        let plane = usize::from(kind(cell)) * 4 + relative(color(cell), perspective);
        (plane * SQUARES + oriented) as u16
    }

    fn hand_row(&self, color: u8, piece: u8, slot: u8, perspective: u8) -> u16 {
        let kind = piece as usize;
        (self.hand_offsets[kind]
            + relative(color, perspective) * usize::from(INVENTORY[kind])
            + usize::from(slot)) as u16
    }

    fn turn_row(&self, side: u8, perspective: u8) -> u16 {
        (self.turn_offset + relative(side, perspective)) as u16
    }

    pub fn rows<'a>(
        &'a self,
        position: &'a Position,
        perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        let board = squares(position.occupied)
            .map(move |sq| Self::board_row(sq as Square, position.cells[sq], perspective));
        let hands = position
            .hands
            .iter()
            .enumerate()
            .flat_map(move |(color, hand)| {
                hand.iter().enumerate().flat_map(move |(piece, &count)| {
                    (0..count)
                        .map(move |slot| self.hand_row(color as u8, piece as u8, slot, perspective))
                })
            });
        board
            .chain(hands)
            .chain(std::iter::once(self.turn_row(position.side, perspective)))
    }

    pub fn bucket(&self, position: &Position) -> usize {
        ((position.occupied.count() as usize).saturating_sub(1) * BUCKETS / self.max_pieces)
            .min(BUCKETS - 1)
    }

    pub fn perspectives(side: u8) -> [Option<u8>; 2] {
        [Some(side), TEAMS.then(|| NEXT[side as usize])]
    }
}

fn relative(seat: u8, perspective: u8) -> usize {
    let index = [0, 2, 1, 3];
    (index[seat as usize] + 4 - index[perspective as usize]) & 3
}

fn feature_value(piece: u8, role: usize) -> i32 {
    let value = material(pack(0, piece));
    if TEAMS {
        if role % 2 == 0 { value / 2 } else { -value / 2 }
    } else if role == 0 {
        value * 2
    } else {
        -value * 2 / 3
    }
}

pub trait Network {
    type Accumulator: Copy + core::fmt::Debug + Eq;
    fn layout(&self) -> &FeatureLayout;
    fn empty(&self) -> Self::Accumulator;
    fn update(&self, acc: &mut Self::Accumulator, row: u16, add: bool);
    fn evaluate(
        &self,
        us: &Self::Accumulator,
        them: Option<&Self::Accumulator>,
        bucket: usize,
    ) -> i32;
}

fn refresh<N: Network>(model: &N, position: &Position) -> [N::Accumulator; 4] {
    std::array::from_fn(|seat| {
        let mut acc = model.empty();
        for row in model.layout().rows(position, seat as u8) {
            model.update(&mut acc, row, true);
        }
        acc
    })
}

pub fn evaluate<N: Network>(model: &N, position: &Position) -> i32 {
    Evaluator::new(model, position).score(position, position.side)
}

#[derive(Clone, Copy)]
struct Delta {
    mv: Move,
    undo: Undo,
    placed: u8,
    flipped_seats: [u8; 4],
    hand: Option<(u8, u8, bool)>,
    next: u8,
}

impl Delta {
    fn new(position: &Position, mv: Move, undo: Undo) -> Self {
        let flipped_seats = undo.flipped.map(|square| {
            if square == OFF {
                0
            } else {
                color(position.cells[square as usize])
            }
        });
        let captured = undo.cells.1;
        let hand = if mv == Move::RESIGN {
            None
        } else if let Some(piece) = mv.drop_piece() {
            Some((
                piece,
                position.hands[undo.seat as usize][piece as usize],
                false,
            ))
        } else if captured != EMPTY {
            let piece = def(kind(captured)).base as u8;
            Some((
                piece,
                position.hands[undo.seat as usize][piece as usize] - 1,
                true,
            ))
        } else {
            None
        };
        Self {
            mv,
            undo,
            placed: if mv == Move::RESIGN {
                EMPTY
            } else {
                position.cells[mv.to as usize]
            },
            flipped_seats,
            hand,
            next: position.side,
        }
    }

    fn apply<N: Network>(self, model: &N, seat: u8, acc: &mut N::Accumulator) {
        let layout = model.layout();
        let mut board = |square, cell, add| {
            model.update(acc, FeatureLayout::board_row(square, cell, seat), add);
        };
        if let Some(from) = self.mv.from() {
            board(from, self.undo.cells.0, false);
        }
        let captured = self.undo.cells.1;
        if captured != EMPTY {
            board(self.mv.to, captured, false);
        }
        if self.placed != EMPTY {
            board(self.mv.to, self.placed, true);
        }
        for (square, color) in self.undo.flipped.into_iter().zip(self.flipped_seats) {
            if square == OFF {
                break;
            }
            board(square, pack(color, KING), false);
            board(square, pack(color, GHOST), true);
        }
        if let Some((piece, slot, add)) = self.hand {
            model.update(acc, layout.hand_row(self.undo.seat, piece, slot, seat), add);
        }
        if self.undo.seat != self.next {
            model.update(acc, layout.turn_row(self.undo.seat, seat), false);
            model.update(acc, layout.turn_row(self.next, seat), true);
        }
    }
}

struct Frame<A: Copy> {
    delta: Option<Delta>,
    accumulators: [Cell<Option<A>>; 4],
}

struct Evaluator<'a, N: Network> {
    model: &'a N,
    frames: Vec<Frame<N::Accumulator>>,
    ply: usize,
}

impl<'a, N: Network> Evaluator<'a, N> {
    fn new(model: &'a N, position: &Position) -> Self {
        let root = Frame {
            delta: None,
            accumulators: refresh(model, position).map(|acc| Cell::new(Some(acc))),
        };
        Self {
            model,
            frames: vec![root],
            ply: 0,
        }
    }

    fn accumulator(&self, ply: usize, seat: u8) -> N::Accumulator {
        let frame = &self.frames[ply];
        let cached = &frame.accumulators[seat as usize];
        if let Some(value) = cached.get() {
            return value;
        }
        // Every frame keeps only the move's feature changes until an
        // evaluation needs this perspective. Parents survive sibling moves.
        let mut value = self.accumulator(ply - 1, seat);
        frame.delta.unwrap().apply(self.model, seat, &mut value);
        cached.set(Some(value));
        value
    }
}

use super::search::Evaluation;
impl<N: Network> Evaluation for Evaluator<'_, N> {
    const EXPENSIVE: bool = true;
    fn score(&self, position: &Position, seat: u8) -> i32 {
        let them =
            FeatureLayout::perspectives(seat)[1].map(|other| self.accumulator(self.ply, other));
        let us = self.accumulator(self.ply, seat);
        self.model
            .evaluate(&us, them.as_ref(), self.model.layout().bucket(position))
    }
    fn push(&mut self, position: &Position, mv: Move, undo: &Undo) {
        self.ply += 1;
        let delta = Some(Delta::new(position, mv, *undo));
        if let Some(frame) = self.frames.get_mut(self.ply) {
            frame.delta = delta;
            for accumulator in &frame.accumulators {
                accumulator.set(None);
            }
        } else {
            self.frames.push(Frame {
                delta,
                accumulators: std::array::from_fn(|_| Cell::new(None)),
            });
        }
    }
    fn pop(&mut self, _position: &Position, _mv: Move, _undo: &Undo) {
        self.ply -= 1;
    }
}

impl Game {
    pub fn search_with_nnue<N: Network>(
        &self,
        depth: u8,
        ms: u32,
        nodes: u32,
        model: &N,
    ) -> Result<SearchResult<Move>, String> {
        self.search_using(depth, ms, nodes, Evaluator::new(model, &self.position))
    }

    /// `search_view` with a network.
    pub fn search_view_with_nnue<N: Network>(
        &self,
        seat: u8,
        nodes: u32,
        model: &N,
    ) -> Result<SearchResult<Move>, String> {
        self.view_using(seat, nodes, Evaluator::new(model, &self.position))
    }
}

const _: () = assert!(BOARD_ROWS < u16::MAX as usize);

#[cfg(test)]
mod tests {
    use super::*;

    struct TestNet(FeatureLayout);
    impl Network for TestNet {
        type Accumulator = u64;
        fn layout(&self) -> &FeatureLayout {
            &self.0
        }
        fn empty(&self) -> u64 {
            0
        }
        fn update(&self, acc: &mut u64, row: u16, add: bool) {
            let value = mix64(u64::from(row));
            *acc = if add {
                acc.wrapping_add(value)
            } else {
                acc.wrapping_sub(value)
            };
        }
        fn evaluate(&self, us: &u64, them: Option<&u64>, bucket: usize) -> i32 {
            (mix64(*us ^ them.copied().unwrap_or_default().rotate_left(23) ^ bucket as u64) % 2000)
                as i32
                - 1000
        }
    }

    #[test]
    fn incremental_accumulators_match_refresh_for_four_perspectives() {
        use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
        let mut rng = StdRng::seed_from_u64(270);
        let model = TestNet(FeatureLayout::new().unwrap());
        for _ in 0..4 {
            let mut game = Game::start();
            let mut evaluator = Evaluator::new(&model, &game.position);
            let mut moves = Vec::new();
            for _ in 0..125 {
                let mv = match game.moves().choose(&mut rng) {
                    Some(_) if !TEAMS && moves.len() == 40 => Move::RESIGN,
                    Some(&mv) => mv,
                    None => break,
                };
                let undo = game.position.push(mv).unwrap();
                evaluator.push(&game.position, mv, &undo);
                let seat = game.side_to_move();
                assert_eq!(
                    evaluator.accumulator(evaluator.ply, seat),
                    refresh(&model, &game.position)[seat as usize]
                );
                moves.push((mv, undo));
            }
            while let Some((mv, undo)) = moves.pop() {
                evaluator.pop(&game.position, mv, &undo);
                game.position.pop(mv, undo);
                assert_eq!(
                    std::array::from_fn(|seat| evaluator.accumulator(evaluator.ply, seat as u8)),
                    refresh(&model, &game.position)
                );
            }
        }
    }
    struct FullEvaluation<'a>(Evaluator<'a, TestNet>);
    impl Evaluation for FullEvaluation<'_> {
        fn score(&self, position: &Position, seat: u8) -> i32 {
            self.0.score(position, seat)
        }
        fn push(&mut self, position: &Position, mv: Move, undo: &Undo) {
            self.0.push(position, mv, undo);
        }
        fn pop(&mut self, position: &Position, mv: Move, undo: &Undo) {
            self.0.pop(position, mv, undo);
        }
    }

    #[test]
    fn scoring_only_the_selected_leaf_matches_full_max_n() {
        if TEAMS {
            return;
        }
        let game = Game::start();
        let model = TestNet(FeatureLayout::new().unwrap());
        let fast = game.search_with_nnue(100, u32::MAX, 5_000, &model).unwrap();
        let full = game
            .search_using(
                100,
                u32::MAX,
                5_000,
                FullEvaluation(Evaluator::new(&model, game.current())),
            )
            .unwrap();
        assert_eq!(fast.best_move, full.best_move);
        assert_eq!(fast.score, full.score);
        assert_eq!(fast.completed_depth, full.completed_depth);
        assert_eq!(fast.states, full.states);
    }
}
