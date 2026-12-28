//! Inference and shared incremental features for Minase Chu shogi networks.
use super::super::{Cell, ClassicalGame, ClassicalMove, Outcome, lion as is_lion};
use super::{ChuMove, ChuPosition, Chushogi, SearchResult, search_game};
use crate::extended::search::SearchGame;
use sha2::{Digest, Sha256};

const HEADER: usize = 192;
const SQUARES: usize = 144;
const PIECE_STATES: usize = 47;
const BOARD_FEATURES: usize = 2 * PIECE_STATES * SQUARES;
const FEATURES: usize = BOARD_FEATURES + SQUARES;
#[path = "minase_layer_stack.rs"]
mod layer_stack;
use layer_stack::{LayerStack, Reader, transformer_hash};

const WIDTH: usize = 128;
const ARCHITECTURE: &[u8] = b"features=P;ft=128;linear=tapered2;head=direct-screlu";

// Minase piece states in the order of CHU_PIECES. Promotions that acquire the
// same movement share Minase's unpromotable state, irrespective of origin.
const STATES: [usize; super::CHU_PIECES.len()] = [
    29, 31, 43, 44, 35, 36, 11, 37, 38, 20, 39, 42, 40, 32, 41, 45, 46, 30, 33, 34, 10, 17, 22, 5,
    7, 8, 9, 27, 28, 21, 4, 6, 23, 26, 20, 10, 12, 25, 24,
];

pub struct MinaseNnue(Network);

enum Network {
    V2(V2),
    /// The same network as V2 in the format of Minase 3.7.
    Direct(V2),
    V3(Box<LayerStack>),
}

impl MinaseNnue {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(b"MNUE") {
            V2::from_bytes(bytes).map(|model| Self(Network::V2(model)))
        } else if bytes.starts_with(b"DSA1") {
            V2::from_direct_bytes(&bytes[4..])
                .map(|model| Self(Network::Direct(model)))
                .map_err(|e| format!("NNUE_INVALID_MINASE: {e}"))
        } else {
            LayerStack::from_bytes(bytes).map(|model| Self(Network::V3(Box::new(model))))
        }
    }

    pub fn format(&self) -> &'static str {
        match self.0 {
            Network::V2(_) => "minase-mnue-v5",
            Network::Direct(_) => "minase-direct",
            Network::V3(_) => "minase-layer-stack",
        }
    }

    pub fn search(
        &self,
        game: ClassicalGame<Chushogi>,
        depth: u8,
        timeout_ms: u32,
        nodes: u32,
    ) -> Result<SearchResult<ChuMove>, String> {
        match &self.0 {
            Network::V2(model) | Network::Direct(model) => search_game(
                &mut NnueGame::new(game, model),
                depth,
                timeout_ms,
                nodes,
                None,
            ),
            Network::V3(model) => search_game(
                &mut NnueGame::new(game, model.as_ref()),
                depth,
                timeout_ms,
                nodes,
                None,
            ),
        }
    }
}

struct V2 {
    linear: Box<[[i16; 2]]>,
    weights: Box<[[i16; WIDTH]]>,
    bias: [i16; WIDTH],
    output: [[i16; WIDTH]; 2],
    output_bias: i32,
    scale: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Accumulator<const N: usize> {
    /// `check_hidden` bounds these sums on loading.
    hidden: [[i16; N]; 2],
    linear: [[i32; 2]; 2],
    pieces: usize,
    lion_square: Option<usize>,
}

impl V2 {
    fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let invalid = |message| format!("NNUE_INVALID_MINASE: {message}");
        if !bytes.starts_with(b"MNUE\x05\0\0\0") || bytes.len() < HEADER {
            return Err(invalid("expected a Minase MNUE v5 file"));
        }
        let arch_end = 8 + ARCHITECTURE.len();
        if &bytes[8..arch_end] != ARCHITECTURE
            || bytes[arch_end..104].iter().any(|&byte| byte != 0)
            || u32::from_le_bytes(bytes[104..108].try_into().unwrap()) as usize != WIDTH
        {
            return Err(invalid(
                "expected the Minase v2.6 P-type 128 direct-SCReLU architecture",
            ));
        }
        let cp_per_logit = f32::from_le_bytes(bytes[108..112].try_into().unwrap());
        if !(0.0 < cp_per_logit && cp_per_logit <= 100_000.0)
            || bytes[176..HEADER].iter().any(|&byte| byte != 0)
        {
            return Err(invalid("invalid scale or reserved header bytes"));
        }
        // The model's move-ordering piece values are metadata for Minase's
        // search. Haitaka keeps its own move ordering.
        let linear_end = HEADER + FEATURES * 4;
        let weights_start = linear_end + PIECE_STATES * 4;
        let bias_start = weights_start + FEATURES * WIDTH * 2;
        let output_start = bias_start + WIDTH * 4;
        let output_bias_start = output_start + WIDTH * 4;
        if bytes.len() != output_bias_start + 4 {
            return Err(invalid("incorrect weight file length"));
        }
        if Sha256::digest(&bytes[HEADER..])[..] != bytes[144..176] {
            return Err(invalid("weight checksum mismatch"));
        }
        let linear = bytes[HEADER..linear_end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| {
                [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ]
            })
            .collect();
        let weights = bytes[weights_start..bias_start]
            .as_chunks::<{ WIDTH * 2 }>()
            .0
            .iter()
            .map(|b| read_i16_row(b))
            .collect::<Box<[_]>>();
        let bias = std::array::from_fn(|i| {
            i32::from_le_bytes(bytes[bias_start + i * 4..][..4].try_into().unwrap())
        });
        let output = std::array::from_fn(|side| {
            read_i16_row(&bytes[output_start + side * WIDTH * 2..][..WIDTH * 2])
        });
        let output_bias = i32::from_le_bytes(bytes[output_bias_start..].try_into().unwrap());
        if weights.iter().flatten().any(|v| v.unsigned_abs() > 1016)
            || bias.iter().any(|v| v.unsigned_abs() > 1016)
            || output.iter().flatten().any(|v| v.unsigned_abs() > 8192)
            || output_bias.unsigned_abs() > 4_161_536
        {
            return Err(invalid("quantized parameter out of range"));
        }
        Ok(Self {
            linear,
            bias: check_hidden(&bias, &weights).map_err(invalid)?,
            weights,
            output,
            output_bias,
            scale: (f64::from(cp_per_logit) * 65_536.0 / (127.0 * 4096.0)).round_ties_even() as i64,
        })
    }
}

impl V2 {
    /// Read a `DSA1` file after its magic: width, output multiplier, feature
    /// hash, the four LEB128 blocks (biases, first-layer weights, linear
    /// weights, output weights) and the output bias.
    fn from_direct_bytes(bytes: &[u8]) -> Result<Self, &'static str> {
        let mut file = Reader(bytes);
        if file.u32()? as usize != WIDTH {
            return Err("expected a DSA1 network of width 128");
        }
        let scale = file.i32()?;
        if scale <= 0 {
            return Err("invalid DSA1 output multiplier");
        }
        if file.u32()? != transformer_hash(b'A', WIDTH) {
            return Err("DSA1 feature hash mismatch");
        }
        let mut block = file.leb_block(WIDTH)?;
        let mut bias = [0; WIDTH];
        for value in &mut bias {
            *value = i32::from(block.signed_i16()?);
        }
        block.finish()?;
        let mut block = file.leb_block(FEATURES * WIDTH)?;
        let mut weights = Vec::with_capacity(FEATURES);
        for _ in 0..FEATURES {
            let mut row = [0; WIDTH];
            for value in &mut row {
                *value = block.signed_i16()?;
            }
            weights.push(row);
        }
        block.finish()?;
        let mut block = file.leb_block(FEATURES * 2)?;
        let mut linear = Vec::with_capacity(FEATURES);
        for _ in 0..FEATURES {
            linear.push([block.signed_i16()?, block.signed_i16()?]);
        }
        block.finish()?;
        let mut block = file.leb_block(WIDTH * 2)?;
        let mut output = [[0; WIDTH]; 2];
        for value in output.as_flattened_mut() {
            *value = block.signed_i16()?;
        }
        block.finish()?;
        let output_bias = file.i32()?;
        file.finish()?;
        // The bound keeps the output sum within an i32.
        if output.iter().flatten().any(|v| v.unsigned_abs() > 8192)
            || output_bias.unsigned_abs() > 4_161_536
        {
            return Err("DSA1 output weight out of range");
        }
        Ok(Self {
            linear: linear.into(),
            bias: check_hidden(&bias, &weights)?,
            weights: weights.into(),
            output,
            output_bias,
            scale: i64::from(scale),
        })
    }
}

trait Model<const N: usize> {
    fn bias(&self) -> [i16; N];
    fn row(&self, feature: usize) -> &[i16; N];
    fn linear(&self, feature: usize) -> [i32; 2];
    fn evaluate(&self, acc: &Accumulator<N>, side: usize) -> i32;

    fn add_feature(&self, acc: &mut Accumulator<N>, side: usize, feature: usize) {
        for (sum, weight) in acc.linear[side].iter_mut().zip(self.linear(feature)) {
            *sum += weight;
        }
        for (sum, &weight) in acc.hidden[side].iter_mut().zip(self.row(feature)) {
            *sum += weight;
        }
    }

    fn refresh(&self, pos: &ChuPosition, lion_square: Option<usize>) -> Accumulator<N> {
        let mut acc = Accumulator {
            hidden: [self.bias(); 2],
            linear: [[0; 2]; 2],
            pieces: 0,
            lion_square,
        };
        for (square, cell) in pos.cells.iter().enumerate() {
            if let Some(cell) = cell {
                for side in 0..2 {
                    self.add_feature(&mut acc, side, board_feature(square, *cell, side));
                }
                acc.pieces += 1;
            }
        }
        if let Some(square) = lion_square {
            for side in 0..2 {
                self.add_feature(
                    &mut acc,
                    side,
                    BOARD_FEATURES + relative_square(square, side),
                );
            }
        }
        acc
    }

    /// The accumulator after `mv`. Every changed feature is collected first,
    /// so each perspective is rewritten in a single pass.
    fn after_move(
        &self,
        old: &Accumulator<N>,
        before: &ChuPosition,
        after: &ChuPosition,
        mv: ChuMove,
    ) -> Accumulator<N> {
        let ClassicalMove::Move { from, path, .. } = mv else {
            unreachable!("Chu shogi only has board moves");
        };
        let mut added = Changes::default();
        let mut removed = Changes::default();
        let mut squares = [usize::MAX; 3];
        for (i, at) in std::iter::once(from)
            .chain(path.iter().copied())
            .enumerate()
        {
            let square = ChuPosition::index(at).unwrap();
            if squares[..i].contains(&square) {
                continue;
            }
            squares[i] = square;
            if before.cells[square] == after.cells[square] {
                continue;
            }
            if let Some(cell) = before.cells[square] {
                removed.push([0, 1].map(|side| board_feature(square, cell, side)));
            }
            if let Some(cell) = after.cells[square] {
                added.push([0, 1].map(|side| board_feature(square, cell, side)));
            }
        }
        // A side adds and removes one piece per changed square at most.
        let pieces = old.pieces + added.count - removed.count;
        let lion_square = lion_capture_square(before, mv);
        if old.lion_square != lion_square {
            for (square, changes) in [(old.lion_square, &mut removed), (lion_square, &mut added)] {
                if let Some(square) = square {
                    changes.push([0, 1].map(|side| BOARD_FEATURES + relative_square(square, side)));
                }
            }
        }
        let mut linear = old.linear;
        for (changes, sign) in [(&removed, -1), (&added, 1)] {
            for features in changes.features() {
                for (sums, &feature) in linear.iter_mut().zip(features) {
                    for (sum, weight) in sums.iter_mut().zip(self.linear(feature)) {
                        *sum += sign * weight;
                    }
                }
            }
        }
        Accumulator {
            hidden: [0, 1].map(|side| {
                let rows = |changes: &Changes| {
                    let mut rows = [&[0; N]; Changes::MAX];
                    for (row, features) in rows.iter_mut().zip(changes.features()) {
                        *row = self.row(features[side]);
                    }
                    rows
                };
                let (plus, minus) = (rows(&added), rows(&removed));
                rewrite(
                    &old.hidden[side],
                    &plus[..added.count],
                    &minus[..removed.count],
                )
            }),
            linear,
            pieces,
            lion_square,
        }
    }
}

/// Feature indices, one per perspective, that one turn adds or removes.
#[derive(Default)]
struct Changes {
    features: [[usize; 2]; Self::MAX],
    count: usize,
}
impl Changes {
    /// Three squares and the lion square.
    const MAX: usize = 4;
    fn push(&mut self, features: [usize; 2]) {
        self.features[self.count] = features;
        self.count += 1;
    }
    fn features(&self) -> &[[usize; 2]] {
        &self.features[..self.count]
    }
}

/// Whether a hidden sum of any position fits an i16: the bias, the 92 pieces
/// and the lion square at their largest weights.
pub(super) fn check_hidden<const N: usize>(
    bias: &[i32; N],
    weights: &[[i16; N]],
) -> Result<[i16; N], &'static str> {
    let mut column = vec![0u16; weights.len()];
    for (i, bias) in bias.iter().enumerate() {
        for (value, row) in column.iter_mut().zip(weights) {
            *value = row[i].unsigned_abs();
        }
        let at = column.len() - 93;
        let (_, &mut least, above) = column.select_nth_unstable(at);
        let sum = u32::from(least) + above.iter().map(|&v| u32::from(v)).sum::<u32>();
        if sum + bias.unsigned_abs() > i16::MAX as u32 {
            return Err("hidden sums may leave 16 bits");
        }
    }
    Ok(bias.map(|v| v as i16))
}

/// `old` plus the rows of `plus` minus those of `minus`.
fn rewrite<const N: usize>(old: &[i16; N], plus: &[&[i16; N]], minus: &[&[i16; N]]) -> [i16; N] {
    let mut out = [0; N];
    match (plus, minus) {
        // A quiet move, and a capture.
        ([a], [b]) => {
            for i in 0..N {
                out[i] = old[i].wrapping_add(a[i]).wrapping_sub(b[i]);
            }
        }
        ([a], [b, c]) => {
            for i in 0..N {
                out[i] = old[i]
                    .wrapping_add(a[i])
                    .wrapping_sub(b[i])
                    .wrapping_sub(c[i]);
            }
        }
        _ => {
            out = *old;
            for row in plus {
                for (sum, &weight) in out.iter_mut().zip(row.iter()) {
                    *sum = sum.wrapping_add(weight);
                }
            }
            for row in minus {
                for (sum, &weight) in out.iter_mut().zip(row.iter()) {
                    *sum = sum.wrapping_sub(weight);
                }
            }
        }
    }
    out
}

fn board_feature(square: usize, cell: Cell, side: usize) -> usize {
    let enemy = usize::from(cell.color as usize != side);
    (enemy * PIECE_STATES + STATES[cell.piece.0 as usize]) * SQUARES + relative_square(square, side)
}

impl Model<WIDTH> for V2 {
    fn bias(&self) -> [i16; WIDTH] {
        self.bias
    }

    fn row(&self, feature: usize) -> &[i16; WIDTH] {
        &self.weights[feature]
    }

    fn linear(&self, feature: usize) -> [i32; 2] {
        self.linear[feature].map(i32::from)
    }

    fn evaluate(&self, acc: &Accumulator<WIDTH>, side: usize) -> i32 {
        let phase = acc.pieces.saturating_sub(2).min(90) as i64;
        let [opening, ending] = acc.linear[side].map(i64::from);
        let linear = (phase * opening + (90 - phase) * ending) / 720;
        let mut output = self.output_bias;
        for (perspective, weights) in [side, side ^ 1].into_iter().zip(&self.output) {
            for (&value, &weight) in acc.hidden[perspective].iter().zip(weights) {
                let value = value.clamp(0, 127);
                output += i32::from((value * value) >> 7) * i32::from(weight);
            }
        }
        let nonlinear = (i64::from(output) * self.scale + 32_768) >> 16;
        (linear + nonlinear).clamp(-28_999, 28_999) as i32
    }
}

fn read_i16_row(bytes: &[u8]) -> [i16; WIDTH] {
    std::array::from_fn(|i| i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]))
}

fn relative_square(square: usize, side: usize) -> usize {
    // Haitaka indexes from 1a in file-major order. Minase indexes features
    // from 12l in rank-major order for Black, reversing only ranks for White.
    let file = 11 - square / 12;
    let rank = square % 12;
    let rank = if side == 0 { 11 - rank } else { rank };
    rank * 12 + file
}

fn lion(cell: Cell) -> bool {
    is_lion::<Chushogi>(cell)
}

fn lion_capture_square(before: &ChuPosition, mv: ChuMove) -> Option<usize> {
    let ClassicalMove::Move { from, path, .. } = mv else {
        unreachable!("Chu shogi only has board moves");
    };
    let mover = before.cells[ChuPosition::index(from).unwrap()].unwrap();
    if lion(mover) {
        return None;
    }
    // Minase keeps the last lion captured anywhere in the completed move.
    // The Shogitter rule flag describes only the final hop.
    path.iter()
        .rev()
        .map(|&at| ChuPosition::index(at).unwrap())
        .find(|&square| {
            before.cells[square].is_some_and(|cell| cell.color != mover.color && lion(cell))
        })
}

struct NnueGame<'a, M, const N: usize> {
    game: ClassicalGame<Chushogi>,
    model: &'a M,
    stack: Vec<Accumulator<N>>,
}

impl<'a, M: Model<N>, const N: usize> NnueGame<'a, M, N> {
    fn new(game: ClassicalGame<Chushogi>, model: &'a M) -> Self {
        let capture = game
            .played
            .last()
            .zip(game.history.iter().rev().nth(1))
            .and_then(|(&mv, before)| lion_capture_square(before, mv));
        let root = model.refresh(game.current(), capture);
        Self {
            game,
            model,
            stack: vec![root],
        }
    }
}

impl<M: Model<N>, const N: usize> SearchGame for NnueGame<'_, M, N> {
    type Move = ChuMove;
    const SCHEMA: u8 = ClassicalGame::<Chushogi>::SCHEMA;
    const REDUCE_QUIET_MOVES: bool = ClassicalGame::<Chushogi>::REDUCE_QUIET_MOVES;
    const STAGED_MOVES: bool = ClassicalGame::<Chushogi>::STAGED_MOVES;
    const NO_MOVE_LOSES: bool = ClassicalGame::<Chushogi>::NO_MOVE_LOSES;

    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<ChuMove>> {
        SearchGame::moves(&self.game, limit, stop)
    }

    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<ChuMove>> {
        self.game.tactical_moves(stop)
    }

    fn tactical_moves_onto(
        &self,
        landing: [u16; 2],
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<ChuMove>> {
        self.game.tactical_moves_onto(landing, stop)
    }

    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        SearchGame::outcome(&self.game, stop)
    }

    fn side(&self) -> u8 {
        self.game.side()
    }

    fn evaluate(&self) -> i32 {
        self.model
            .evaluate(self.stack.last().unwrap(), self.side() as usize)
    }

    fn push(&mut self, mv: ChuMove) {
        let parent = self.game.history.len() - 1;
        SearchGame::push(&mut self.game, mv);
        self.stack.push(self.model.after_move(
            self.stack.last().unwrap(),
            &self.game.history[parent],
            self.game.current(),
            mv,
        ));
    }

    fn pop(&mut self) {
        SearchGame::pop(&mut self.game);
        self.stack.pop();
    }

    fn key(&self) -> u64 {
        self.game.key()
    }
    fn position_key(&self) -> u64 {
        self.game.position_key()
    }
    fn history_key(&self, mv: ChuMove) -> Option<u32> {
        self.game.history_key(mv)
    }
    fn reducible(&self, mv: ChuMove) -> bool {
        self.game.reducible(mv)
    }
    fn push_null(&mut self) -> bool {
        // Passing changes no feature, only the side to move.
        let pushed = self.game.push_null();
        if pushed {
            self.stack.push(self.stack.last().unwrap().clone());
        }
        pushed
    }
    fn pop_null(&mut self) {
        self.game.pop_null();
        self.stack.pop();
    }

    fn capture_value(&self, mv: ChuMove) -> i32 {
        self.game.capture_value(mv)
    }

    fn promotion(mv: ChuMove) -> bool {
        ClassicalGame::<Chushogi>::promotion(mv)
    }

    fn quiet_for_reduction(&self, mv: ChuMove) -> bool {
        self.game.quiet_for_reduction(mv)
    }

    fn royal_threatened(&self, side: u8) -> bool {
        self.game.royal_threatened(side)
    }
    fn mover_value(&self, mv: Self::Move) -> i32 {
        self.game.mover_value(mv)
    }
    fn loses_exchange(&self, mv: Self::Move, margin: i32) -> bool {
        self.game.loses_exchange(mv, margin)
    }
    fn landing(&self, mv: ChuMove) -> Option<[u16; 2]> {
        self.game.landing(mv)
    }
    fn captures_royal(&self, mv: ChuMove) -> bool {
        self.game.captures_royal(mv)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extended::chu::{
        ChuGame, PathMove, start_position_json,
        tests::{game, kings, one, two},
        to_classical_move,
    };

    #[test]
    #[ignore = "requires Minase v2.6.0 nnue.bin via HAITAKA_MINASE_NNUE"]
    fn minase_nnue_scores_and_incremental_updates_match() {
        let path = std::env::var_os("HAITAKA_MINASE_NNUE").expect("set path to Minase nnue.bin");
        let mut bytes = std::fs::read(path).unwrap();
        let network = MinaseNnue::from_bytes(&bytes).unwrap();
        assert_eq!(network.format(), "minase-mnue-v5");
        let Network::V2(model) = network.0 else {
            unreachable!()
        };
        bytes[HEADER] ^= 1;
        assert!(matches!(MinaseNnue::from_bytes(&bytes), Err(e) if e.contains("checksum")));
        assert!(matches!(MinaseNnue::from_bytes(&bytes[..HEADER]), Err(e) if e.contains("length")));

        check_positions(&model, [28, 3784, -4493, -3845, -1253, -1986, 2017]);
    }

    /// The published DSA1 file loads, and a v2.6 network written as DSA1 is
    /// the same network.
    #[test]
    #[ignore = "requires HAITAKA_MINASE_NNUE and a DSA1 model via HAITAKA_MINASE_DIRECT_NNUE"]
    fn minase_direct_format_is_the_v2_network() {
        let read = |name| std::fs::read(std::env::var_os(name).expect("set the model path"));
        let mut direct = read("HAITAKA_MINASE_DIRECT_NNUE").unwrap();
        let network = MinaseNnue::from_bytes(&direct).unwrap();
        assert_eq!(network.format(), "minase-direct");
        direct.pop();
        assert!(MinaseNnue::from_bytes(&direct).is_err());

        let v2 = V2::from_bytes(&read("HAITAKA_MINASE_NNUE").unwrap()).unwrap();
        let mut bytes = b"DSA1".to_vec();
        bytes.extend((WIDTH as u32).to_le_bytes());
        bytes.extend((v2.scale as i32).to_le_bytes());
        bytes.extend(transformer_hash(b'A', WIDTH).to_le_bytes());
        let mut block = |values: &mut dyn Iterator<Item = i16>| {
            let mut data = Vec::new();
            for value in values {
                let mut value = i32::from(value);
                loop {
                    let byte = (value & 0x7f) as u8;
                    value >>= 7;
                    let done = value == if byte & 0x40 == 0 { 0 } else { -1 };
                    data.push(byte | if done { 0 } else { 0x80 });
                    if done {
                        break;
                    }
                }
            }
            bytes.extend(b"COMPRESSED_LEB128");
            bytes.extend((data.len() as u32).to_le_bytes());
            bytes.extend(data);
        };
        block(&mut v2.bias.iter().map(|&v| v as i16));
        block(&mut v2.weights.iter().flatten().copied());
        block(&mut v2.linear.iter().flatten().copied());
        block(&mut v2.output.iter().flatten().copied());
        bytes.extend(v2.output_bias.to_le_bytes());
        let network = MinaseNnue::from_bytes(&bytes).unwrap();
        let Network::Direct(model) = network.0 else {
            unreachable!()
        };
        check_positions(&model, [28, 3784, -4493, -3845, -1253, -1986, 2017]);
    }

    #[test]
    #[ignore = "requires the public v3.0.1 A model via HAITAKA_MINASE_V3_NNUE"]
    fn minase_v3_matches_upstream_and_incremental_updates() {
        let path = std::env::var_os("HAITAKA_MINASE_V3_NNUE").expect("set path to the v3 network");
        let mut bytes = std::fs::read(path).unwrap();
        let network = MinaseNnue::from_bytes(&bytes).unwrap();
        assert_eq!(network.format(), "minase-layer-stack");
        let Network::V3(model) = network.0 else {
            unreachable!()
        };
        // Scores from upstream v3.0.1's Network::evaluate.
        check_positions(model.as_ref(), [35, 3021, -3777, -3120, -664, -859, 970]);
        let mut falcon = NnueGame::new(
            game(
                &kings(&[([5, 5], "cz", 0), ([5, 4], "bl", 1), ([5, 3], "aa", 1)]),
                0,
                false,
            )
            .game,
            model.as_ref(),
        );
        // Minase's extended SFEN records the lion square 5d in both cases.
        check(&mut falcon, two([5, 5], [5, 4], [5, 5]), -1755);
        let take_twice = two([5, 5], [5, 4], [5, 3]);
        check(&mut falcon, take_twice, -2038);
        falcon.push(to_classical_move(take_twice));
        let restored = ChuGame {
            game: falcon.game.clone(),
        };
        let restored = ChuGame::parse(&restored.to_json()).unwrap();
        assert_eq!(
            NnueGame::new(restored.game, model.as_ref()).evaluate(),
            -2038
        );

        assert!(MinaseNnue::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(MinaseNnue::from_bytes(&bytes).is_err());
        bytes.pop();
        bytes[4] ^= 1;
        assert!(matches!(MinaseNnue::from_bytes(&bytes), Err(e) if e.contains("hash mismatch")));
    }

    fn check_positions<M: Model<N>, const N: usize>(model: &M, scores: [i32; 7]) {
        let [
            initial,
            lion,
            double_capture,
            igui,
            promote,
            senjishi,
            clear_senjishi,
        ] = scores;
        let start = ChuGame::parse(&start_position_json()).unwrap();
        assert_eq!(NnueGame::new(start.game, model).evaluate(), initial);

        let lion_game = game(
            &kings(&[([5, 5], "bl", 0), ([6, 5], "aa", 1), ([7, 5], "ad", 1)]),
            0,
            false,
        );
        let mut lion_game = NnueGame::new(lion_game.game, model);
        check(&mut lion_game, two([5, 5], [6, 5], [7, 5]), double_capture);
        check(&mut lion_game, two([5, 5], [6, 5], [5, 5]), igui);
        assert_eq!(lion_game.evaluate(), lion);

        let promotion = game(&kings(&[([5, 5], "ad", 0)]), 0, false);
        let mut promotion = NnueGame::new(promotion.game, model);
        check(&mut promotion, one([5, 5], [5, 4], true), promote);

        let capture = game(&kings(&[([5, 5], "ag", 0), ([5, 3], "bl", 1)]), 0, false);
        let mut capture = NnueGame::new(capture.game, model);
        let take = one([5, 5], [5, 3], false);
        check(&mut capture, take, senjishi);
        capture.push(to_classical_move(take));
        check(&mut capture, one([12, 1], [11, 1], false), clear_senjishi);
    }

    fn check<M: Model<N>, const N: usize>(
        game: &mut NnueGame<'_, M, N>,
        mv: PathMove,
        expected: i32,
    ) {
        let mv = to_classical_move(mv);
        assert!(game.game.moves().contains(&mv));
        let before = game.stack.last().unwrap().clone();
        game.push(mv);
        assert_eq!(game.evaluate(), expected);
        let refreshed = NnueGame::new(game.game.clone(), game.model);
        assert_eq!(game.stack.last().unwrap(), refreshed.stack.last().unwrap());
        game.pop();
        assert_eq!(game.stack.last().unwrap(), &before);
    }
}
