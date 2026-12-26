//! 四人めだまがえる: numbered pieces that step like a king and capture the
//! next lower number. A seat leaves the game with three captures or with two
//! pieces left, and its place in the final ranking is fixed at that moment.
use super::{MATE, Outcome, PlacedPiece, mix64};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};

mod game;
pub mod nnue;
mod search;
pub use game::{Game, compiled};
use game::{Repetition, clockwise, seat_bit};

pub const RULE_ID: u32 = 122;
pub const NAME: &str = "yonin-medamagaeru";
pub const TEAMS: bool = false;
/// Search scores a seat only where its value is needed.
const LAZY_SCORES: bool = true;
pub const CANDIDATE_SEATS: &[u8] = &[0, 1, 2, 3];

const SIZE: usize = 9;
const SQUARES: usize = 81;
const EMPTY: u8 = u8::MAX;
const OFF: u8 = u8::MAX;
const PROMOTE: u8 = 1 << 7;
/// ① to ⑤, then the promoted ① (a former ⑤) to ⑤.
const PIECES: [&str; 10] = ["zn", "zo", "zp", "zq", "zr", "zs", "zt", "zu", "zv", "zw"];
const NUMBERS: u8 = 5;
const ARMY: usize = 5;
/// South's pieces from file 3 to file 7.
const SETUP: [u8; ARMY] = [4, 2, 0, 1, 3];
/// Leave as a loser with this many pieces, or as a winner with this many captures.
const LOSING_PIECES: u8 = 2;
const WINNING_CAPTURES: u8 = 3;
/// Moves left to each seat once everyone playing has three pieces.
const FINAL_MOVES: u8 = 25;
/// What each final rank is worth to the static evaluation. A first and a last
/// place that is certain is a mate score instead.
const RANK_VALUES: [i32; 4] = [12_000, 4_000, -4_000, -12_000];

type Bits = u128;

fn squares(mut bits: Bits) -> impl Iterator<Item = u8> {
    std::iter::from_fn(move || {
        (bits != 0).then(|| {
            let square = bits.trailing_zeros() as u8;
            bits &= bits - 1;
            square
        })
    })
}

pub const fn same_side(a: u8, b: u8) -> bool {
    a == b
}

fn pack(seat: u8, piece: u8) -> u8 {
    piece * 4 + seat
}
fn color(cell: u8) -> u8 {
    cell & 3
}
fn kind(cell: u8) -> u8 {
    cell >> 2
}
const NUMBER: [u8; PIECES.len()] = [0, 1, 2, 3, 4, 0, 1, 2, 3, 4];
fn number(cell: u8) -> u8 {
    NUMBER[kind(cell) as usize]
}
/// The number one lower, which a piece can capture.
fn prey(number: u8) -> u8 {
    [4, 0, 1, 2, 3][number as usize]
}
fn hunter(number: u8) -> u8 {
    [1, 2, 3, 4, 0][number as usize]
}

/// Squares within one and two steps of each square.
const fn neighbours(distance: i32) -> [Bits; SQUARES] {
    let mut table = [0; SQUARES];
    let mut from = 0;
    while from < SQUARES {
        let (x, y) = ((from / SIZE) as i32, (from % SIZE) as i32);
        let mut to = 0;
        while to < SQUARES {
            let dx = (to / SIZE) as i32 - x;
            let dy = (to % SIZE) as i32 - y;
            if to != from && dx.abs() <= distance && dy.abs() <= distance {
                table[from] |= 1 << to;
            }
            to += 1;
        }
        from += 1;
    }
    table
}
static STEPS: [Bits; SQUARES] = neighbours(1);
static NEAR: [Bits; SQUARES] = neighbours(2);
/// Cheaper than a variable 128-bit shift.
static BIT: [Bits; SQUARES] = {
    let mut table = [0; SQUARES];
    let mut square = 0;
    while square < SQUARES {
        table[square] = 1 << square;
        square += 1;
    }
    table
};

/// A square seen from `seat`, whose own army starts on the last rank.
const fn orient(square: u8, seat: u8) -> u8 {
    let last = SIZE as u8 - 1;
    let (x, y) = (square / SIZE as u8, square % SIZE as u8);
    let (x, y) = match seat {
        0 => (x, y),
        1 => (last - x, last - y),
        2 => (last - y, x),
        _ => (y, last - x),
    };
    x * SIZE as u8 + y
}

fn index([x, y]: [u16; 2]) -> Option<u8> {
    let on_board = |v: u16| (1..=SIZE as u16).contains(&v);
    (on_board(x) && on_board(y)).then(|| ((x - 1) * SIZE as u16 + y - 1) as u8)
}
fn coord(square: u8) -> [u16; 2] {
    let square = u16::from(square);
    [square / SIZE as u16 + 1, square % SIZE as u16 + 1]
}

struct Keys {
    board: [u64; 4 * PIECES.len() * SQUARES],
    captures: [[u64; 4 * ARMY + 1]; 4],
}
fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| Keys {
        board: std::array::from_fn(|i| mix64(i as u64)),
        captures: std::array::from_fn(|seat| {
            std::array::from_fn(|n| {
                if n == 0 {
                    0
                } else {
                    mix64((1 << 20) + ((seat as u64) << 12) + n as u64)
                }
            })
        }),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    from: u8,
    to: u8,
}
impl Move {
    /// The side to move gives up; its pieces leave the board. The only choice
    /// without a legal move, and allowed at any time in a history.
    pub const RESIGN: Self = Self { from: OFF, to: OFF };
    fn board(from: u8, to: u8, promotion: bool) -> Self {
        Self {
            from: from | if promotion { PROMOTE } else { 0 },
            to,
        }
    }
    fn from(self) -> u8 {
        self.from & !PROMOTE
    }
    fn promotes(self) -> bool {
        self != Self::RESIGN && self.from & PROMOTE != 0
    }
    fn wire(self) -> WireMove {
        if self == Self::RESIGN {
            WireMove::Resign { schema_version: 3 }
        } else {
            WireMove::Move {
                schema_version: 3,
                from: coord(self.from()),
                path: [coord(self.to)],
                promotion: self.promotes(),
            }
        }
    }
}
impl Serialize for Move {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.wire().serialize(serializer)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum WireMove {
    Move {
        schema_version: u8,
        from: [u16; 2],
        path: [[u16; 2]; 1],
        promotion: bool,
    },
    Resign {
        schema_version: u8,
    },
}
impl WireMove {
    fn internal(self, _seat: u8) -> Result<Move, String> {
        let at = |coord| index(coord).ok_or("square outside the board");
        match self {
            Self::Move {
                schema_version: 3,
                from,
                path: [to],
                promotion,
            } => Ok(Move::board(at(from)?, at(to)?, promotion)),
            Self::Resign { schema_version: 3 } => Ok(Move::RESIGN),
            _ => Err("unsupported move schemaVersion".into()),
        }
    }
}

/// What the board does not show.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct WireState {
    /// Pieces captured by each seat.
    captures: [u8; 4],
    /// The final rank of each seat that has left the game.
    ranks: [Option<u8>; 4],
    /// Moves left to each seat, once everyone playing has had three pieces.
    #[serde(skip_serializing_if = "Option::is_none")]
    moves_left: Option<[u8; 4]>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WirePosition {
    side_to_move: u8,
    pieces: Vec<PlacedPiece>,
    #[serde(default)]
    hands: [BTreeMap<String, u8>; 4],
    #[serde(default)]
    state: WireState,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Position {
    cells: [u8; SQUARES],
    armies: [Bits; 4],
    numbers: [Bits; NUMBERS as usize],
    status: Status,
    side: u8,
    live: u8,
    /// Everyone playing has three pieces.
    level: bool,
    drawn: bool,
    /// Where the previous mover's piece stands, or `OFF`.
    last: u8,
    /// How many of its latest moves in a row each seat spent on taking a piece
    /// attacked by the previous mover's piece out of that piece's reach.
    evasions: [u16; 4],
    /// Board and captures.
    key: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Status {
    /// Pieces of each seat on the board.
    counts: [u8; 4],
    captures: [u8; 4],
    /// Final ranks, zero while playing.
    ranks: [u8; 4],
    moves_left: Option<[u8; 4]>,
}
impl Status {
    /// The best and the worst rank not taken yet.
    fn open_ranks(&self) -> (u8, u8) {
        let taken = |rank: u8| self.ranks.contains(&rank);
        let mut high = 1;
        while taken(high) {
            high += 1;
        }
        let mut low = 4;
        while taken(low) {
            low -= 1;
        }
        (high, low)
    }
}

/// How far a seat is from leaving as a winner and as a loser.
fn standing(pieces: u8, captures: u8) -> i32 {
    const CAPTURES: [i32; WINNING_CAPTURES as usize] = [0, 1300, 3200];
    const PIECES: [i32; ARMY + 1] = [0, 0, 0, -3200, -1300, 0];
    CAPTURES[usize::from(captures).min(2)] + PIECES[usize::from(pieces)]
}

/// How close the next prey and the next hunter of other seats are to a piece:
/// 0 for further away, 1 for two steps and 2 for one step, as
/// `3 * prey + hunter`.
#[inline]
fn contact_of(square: u8, cell: u8, armies: &[Bits; 4], numbers: &[Bits; 5]) -> usize {
    let near = NEAR[square as usize] & !armies[color(cell) as usize];
    // Tests for any bit: counting is slow without a popcount instruction.
    let level = |number: u8| {
        let there = numbers[number as usize] & near;
        usize::from(there != 0) + usize::from(there & STEPS[square as usize] != 0)
    };
    let n = number(cell);
    3 * level(prey(n)) + level(hunter(n))
}
const CONTACTS: usize = 9;
const CONTACT_VALUES: [i32; CONTACTS] = {
    let (prey, hunter) = ([0, 40, 140], [0, -30, -180]);
    let mut values = [0; CONTACTS];
    let mut i = 0;
    while i < CONTACTS {
        values[i] = prey[i / 3] + hunter[i % 3];
        i += 1;
    }
    values
};

/// The mean value of the ranks from `high` to `low`.
fn expected_rank(high: u8, low: u8) -> i32 {
    let open = &RANK_VALUES[usize::from(high) - 1..usize::from(low)];
    open.iter().sum::<i32>() / open.len().max(1) as i32
}

#[derive(Clone, Copy)]
struct Undo {
    seat: u8,
    cells: (u8, u8),
    /// Pieces of the seats that left, as they stood after the move.
    removed: [(u8, u8); 2 * ARMY],
    removals: u8,
    status: Status,
    live: u8,
    level: bool,
    last: u8,
    evasions: u16,
    key: u64,
}

impl Position {
    fn empty(side: u8) -> Self {
        Self {
            cells: [EMPTY; SQUARES],
            armies: [0; 4],
            numbers: [0; NUMBERS as usize],
            status: Status::default(),
            side,
            live: 0,
            level: false,
            drawn: false,
            last: OFF,
            evasions: [0; 4],
            key: 0,
        }
    }

    fn start() -> Self {
        let mut position = Self::empty(0);
        for (file, piece) in SETUP.into_iter().enumerate() {
            let south = index([file as u16 + 3, 9]).unwrap();
            for seat in 0..4 {
                // The opposite orientation undoes one: only east and west swap.
                position.set(
                    orient(south, [0, 1, 3, 2][seat as usize]),
                    pack(seat, piece),
                );
            }
        }
        position.live = 15;
        position
    }

    fn from_wire(wire: WirePosition) -> Result<Self, String> {
        if wire.side_to_move >= 4 {
            return Err("sideToMove must be a direction from 0 to 3".into());
        }
        if wire.hands.iter().any(|hand| !hand.is_empty()) {
            return Err("captured pieces belong in state.captures, not hands".into());
        }
        let mut position = Self::empty(wire.side_to_move);
        for p in wire.pieces {
            let square = index(p.at).ok_or("piece outside the board")?;
            let piece = PIECES
                .iter()
                .position(|&id| id == p.piece)
                .ok_or("unknown piece")? as u8;
            if p.color >= 4 || position.cells[square as usize] != EMPTY {
                return Err("invalid color or duplicate square".into());
            }
            position.set(square, pack(p.color, piece));
            if usize::from(position.status.counts[p.color as usize]) > ARMY {
                return Err("piece count exceeds the rule inventory".into());
            }
        }
        let WireState {
            captures,
            ranks,
            moves_left,
        } = wire.state;
        if ranks.iter().flatten().any(|rank| !(1..=4).contains(rank)) {
            return Err("ranks must be from 1 to 4".into());
        }
        if moves_left.is_some_and(|left| left.iter().any(|&n| n > FINAL_MOVES)) {
            return Err("movesLeft must be at most 25".into());
        }
        let ranks = ranks.map(Option::unwrap_or_default);
        let over = !ranks.contains(&0);
        let lost = 4 * ARMY as u32 - position.occupied().count_ones();
        if captures.iter().map(|&n| u32::from(n)).sum::<u32>() > lost {
            return Err("piece count exceeds the rule inventory".into());
        }
        for seat in 0..4 {
            let pieces = position.status.counts[seat];
            position.set_captures(seat as u8, captures[seat]);
            if ranks[seat] == 0 {
                if pieces <= LOSING_PIECES || captures[seat] >= WINNING_CAPTURES {
                    return Err("a seat that has left the game needs a rank".into());
                }
                position.live |= seat_bit(seat as u8);
            } else if pieces != 0 && !over {
                return Err("a seat with a rank has no pieces".into());
            }
        }
        position.status.ranks = ranks;
        position.status.moves_left = moves_left;
        position.level = position.is_level();
        if !over {
            if position.live.count_ones() < 2 {
                return Err("the last seat needs a rank".into());
            }
            if position.live & seat_bit(position.side) == 0 {
                return Err("the side to move cannot participate".into());
            }
            position.drawn = position.live == 15
                && position.level
                && moves_left.is_some_and(|left| left == [0; 4] || position.hungry() == 0);
        }
        Ok(position)
    }

    pub fn to_wire(&self) -> WirePosition {
        WirePosition {
            side_to_move: self.side,
            pieces: squares(self.occupied())
                .map(|square| {
                    let cell = self.cells[square as usize];
                    PlacedPiece {
                        at: coord(square),
                        color: color(cell),
                        piece: PIECES[kind(cell) as usize].into(),
                    }
                })
                .collect(),
            hands: Default::default(),
            state: WireState {
                captures: self.status.captures,
                ranks: self.status.ranks.map(|rank| (rank != 0).then_some(rank)),
                moves_left: self.status.moves_left,
            },
        }
    }

    fn occupied(&self) -> Bits {
        self.armies[0] | self.armies[1] | self.armies[2] | self.armies[3]
    }

    fn set(&mut self, square: u8, cell: u8) {
        let old = std::mem::replace(&mut self.cells[square as usize], cell);
        if old != EMPTY {
            self.status.counts[color(old) as usize] -= 1;
            self.toggle(square, old);
        }
        if cell != EMPTY {
            self.status.counts[color(cell) as usize] += 1;
            self.toggle(square, cell);
        }
    }
    #[inline]
    fn toggle(&mut self, square: u8, cell: u8) {
        let bit = BIT[square as usize];
        self.armies[color(cell) as usize] ^= bit;
        self.numbers[NUMBER[kind(cell) as usize] as usize] ^= bit;
        self.key ^= keys().board[cell as usize * SQUARES + square as usize];
    }
    fn set_captures(&mut self, seat: u8, count: u8) {
        let keys = &keys().captures[seat as usize];
        let old = std::mem::replace(&mut self.status.captures[seat as usize], count);
        self.key ^= keys[old as usize] ^ keys[count as usize];
    }

    /// The seats still playing.
    fn live(&self) -> u8 {
        self.live
    }
    fn state_key(&self) -> u64 {
        let status = &self.status;
        let mut rest = u64::from(u32::from_le_bytes(status.ranks));
        if let Some(left) = status.moves_left {
            rest |= (u64::from(u32::from_le_bytes(left)) + 1) << 32;
        }
        if rest == 0 {
            self.key
        } else {
            self.key ^ mix64(rest)
        }
    }
    /// Shogitter counts a repetition when the same seat moved into the position.
    fn repetition_key(&self, mover: u8) -> u64 {
        mix64(self.key ^ ((u64::from(mover) + 1) << 40))
    }
    fn same_state(&self, other: &Self) -> bool {
        self.cells == other.cells && self.status == other.status && self.side == other.side
    }
    fn threatened(&self, _seats: u8) -> bool {
        false
    }

    fn is_level(&self) -> bool {
        (0..4)
            .filter(|&seat| self.live & seat_bit(seat) != 0)
            .all(|seat| self.status.counts[seat as usize] == LOSING_PIECES + 1)
    }
    /// The seats with a piece whose prey is on the board. As in Shogitter,
    /// their own pieces count as prey too.
    fn hungry(&self) -> u8 {
        (0..NUMBERS).fold(0, |seats, n| {
            if self.numbers[prey(n) as usize] == 0 {
                return seats;
            }
            (0..4).fold(seats, |seats, seat| {
                let hunts = self.numbers[n as usize] & self.armies[seat as usize] != 0;
                seats | (u8::from(hunts) << seat)
            })
        }) & self.live
    }

    /// The final ranks, or zeros for a draw, once the game is over.
    fn result(&self, repetition: Repetition) -> Option<[u8; 4]> {
        let ranks = self.status.ranks;
        if self.drawn {
            return Some([0; 4]);
        }
        if self.live == 0 {
            return Some(ranks);
        }
        if repetition.count < 4 {
            return None;
        }
        if self.live == 15 {
            return Some([0; 4]);
        }
        Some(if let Some(chaser) = self.chaser(repetition.window) {
            let (high, low) = self.status.open_ranks();
            self.share(|seat| if seat == chaser { low } else { high })
        } else {
            let (_, low) = self.status.open_ranks();
            self.share(|_| low)
        })
    }
    /// The ranks with every seat still playing given `rank(seat)`.
    fn share(&self, rank: impl Fn(u8) -> u8) -> [u8; 4] {
        std::array::from_fn(|seat| match self.status.ranks[seat] {
            0 => rank(seat as u8),
            taken => taken,
        })
    }
    /// With two seats left, the one that attacked on each of its moves of a
    /// repetition, always answered by moving the attacked piece away.
    fn chaser(&self, window: usize) -> Option<u8> {
        if self.live.count_ones() != 2 {
            return None;
        }
        let other = self.next(self.side);
        [(self.side, other), (other, self.side)]
            .into_iter()
            .find(|&(victim, _)| usize::from(self.evasions[victim as usize]) >= window / 2)
            .map(|(_, chaser)| chaser)
    }

    fn outcome_after(&self, repetition: Repetition) -> Outcome {
        match self.result(repetition) {
            None => Outcome::ONGOING,
            Some(ranks) => ranks
                .iter()
                .position(|&rank| rank == 1)
                .map_or(Outcome::DRAW, |seat| Outcome::win(seat as u8)),
        }
    }
    /// The score of `seat`'s final rank, once it is decided. Other seats may
    /// still be playing.
    fn settled(&self, seat: u8, repetition: Repetition) -> Option<i32> {
        let rank = match self.status.ranks[seat as usize] {
            0 => self.result(repetition)?[seat as usize],
            rank => rank,
        };
        Some(match rank {
            0 => 0,
            1 => MATE,
            4 => -MATE,
            rank => RANK_VALUES[usize::from(rank) - 1],
        })
    }
    fn describe_result(
        &self,
        repetition: Repetition,
        _eliminated: &[u8],
        json: &mut serde_json::Value,
    ) {
        if let Some(ranks) = self.result(repetition).filter(|ranks| ranks[0] != 0) {
            json["ranks"] = serde_json::json!(ranks);
        }
    }

    fn for_pseudo(&self, seat: u8, tactical: bool, mut visit: impl FnMut(Move) -> bool) -> bool {
        let own = self.armies[seat as usize];
        let empty = !self.occupied();
        for from in squares(own) {
            let cell = self.cells[from as usize];
            let victims = self.numbers[prey(number(cell)) as usize] & !own;
            let targets = STEPS[from as usize] & if tactical { victims } else { victims | empty };
            let promotable = if kind(cell) < NUMBERS { victims } else { 0 };
            for to in squares(targets) {
                if promotable & BIT[to as usize] != 0 && visit(Move::board(from, to, true)) {
                    return true;
                }
                if visit(Move::board(from, to, false)) {
                    return true;
                }
            }
        }
        false
    }

    fn moves(
        &self,
        tactical: bool,
        limit: usize,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<Move>> {
        if stop() {
            return None;
        }
        let mut moves = Vec::with_capacity(if tactical { 4 } else { 40 });
        self.for_pseudo(self.side, tactical, |mv| {
            moves.push(mv);
            moves.len() >= limit
        });
        Some(moves)
    }

    fn undo(&self, cells: (u8, u8)) -> Undo {
        Undo {
            seat: self.side,
            cells,
            removed: [(OFF, EMPTY); 2 * ARMY],
            removals: 0,
            status: self.status,
            live: self.live,
            level: self.level,
            last: self.last,
            evasions: self.evasions[self.side as usize],
            key: self.key,
        }
    }

    fn push(&mut self, mv: Move) -> Option<Undo> {
        let seat = self.side;
        if mv == Move::RESIGN {
            let mut undo = self.undo((EMPTY, EMPTY));
            let (_, low) = self.status.open_ranks();
            self.leave(seat, low, &mut undo);
            self.last = OFF;
            self.evasions[seat as usize] = 0;
            self.settle(seat, &mut undo);
            return Some(undo);
        }
        let (from, to) = (mv.from(), mv.to);
        let cell = self.cells[from as usize];
        let target = self.cells[to as usize];
        let mut undo = self.undo((cell, target));
        let evaded = self.last == OFF || {
            let attacker = self.cells[self.last as usize];
            let range = STEPS[self.last as usize];
            attacker != EMPTY
                && prey(number(attacker)) == number(cell)
                && range & BIT[from as usize] != 0
                && range & BIT[to as usize] == 0
        };
        let evasions = &mut self.evasions[seat as usize];
        *evasions = if evaded {
            evasions.saturating_add(1)
        } else {
            0
        };
        self.last = to;
        self.set(from, EMPTY);
        self.set(
            to,
            if mv.promotes() {
                pack(seat, NUMBERS + hunter(number(cell)))
            } else {
                cell
            },
        );
        if target != EMPTY {
            self.set_captures(seat, self.status.captures[seat as usize] + 1);
            self.settle(seat, &mut undo);
        } else {
            if self.level {
                self.count_down(seat);
            }
            self.side = self.next(seat);
        }
        Some(undo)
    }

    fn next(&self, seat: u8) -> u8 {
        clockwise(seat, self.live).next().unwrap_or(seat)
    }

    /// Take a seat's pieces off the board with its final rank.
    fn leave(&mut self, seat: u8, rank: u8, undo: &mut Undo) {
        for square in squares(self.armies[seat as usize]) {
            undo.removed[undo.removals as usize] = (square, self.cells[square as usize]);
            undo.removals += 1;
            self.set(square, EMPTY);
        }
        self.status.ranks[seat as usize] = rank;
        self.live &= !seat_bit(seat);
    }

    /// Judge the position after a capture or a resignation by `seat`.
    #[inline(never)]
    fn settle(&mut self, seat: u8, undo: &mut Undo) {
        let (mut high, mut low) = self.status.open_ranks();
        for direction in 0..4 {
            if self.live & seat_bit(direction) == 0 {
                continue;
            }
            if self.status.counts[direction as usize] <= LOSING_PIECES {
                self.leave(direction, low, undo);
                low -= 1;
            } else if self.status.captures[direction as usize] >= WINNING_CAPTURES {
                self.leave(direction, high, undo);
                high += 1;
            }
        }
        if self.live.count_ones() <= 1 {
            self.finish(|_| high);
        } else {
            self.level = self.is_level();
            if self.level {
                self.count_down(seat);
            }
        }
        self.side = self.next(seat);
    }

    /// Everyone playing has three pieces after a move by `seat`.
    fn count_down(&mut self, seat: u8) {
        let first = self.status.moves_left.is_none();
        let left = self.status.moves_left.get_or_insert([FINAL_MOVES; 4]);
        if !first {
            left[seat as usize] = left[seat as usize].saturating_sub(1);
        }
        let left = *left;
        let hungry = self.hungry();
        let playing = self.live.count_ones();
        let (high, low) = self.status.open_ranks();
        if hungry == 0 {
            if playing == 4 {
                self.drawn = true;
            } else {
                self.finish(|_| low);
            }
        } else if playing == 2 && hungry.count_ones() == 1 {
            self.finish(|seat| {
                if hungry & seat_bit(seat) != 0 {
                    high
                } else {
                    low
                }
            });
        } else if (0..4).all(|seat| self.live & seat_bit(seat) == 0 || left[seat as usize] == 0) {
            if playing == 4 {
                self.drawn = true;
            } else {
                self.finish(|_| low);
            }
        }
    }

    fn finish(&mut self, rank: impl Fn(u8) -> u8) {
        self.status.ranks = self.share(rank);
        self.live = 0;
    }

    fn pop(&mut self, mv: Move, undo: Undo) {
        for &(square, cell) in &undo.removed[..undo.removals as usize] {
            self.set(square, cell);
        }
        if mv != Move::RESIGN {
            self.set(mv.to, undo.cells.1);
            self.set(mv.from(), undo.cells.0);
        }
        self.side = undo.seat;
        self.status = undo.status;
        self.live = undo.live;
        self.level = undo.level;
        self.drawn = false;
        self.last = undo.last;
        self.evasions[undo.seat as usize] = undo.evasions;
        self.key = undo.key;
    }

    /// Captures are worth more to a seat close to its third, and against a
    /// seat close to leaving.
    fn capture_value(&self, mv: Move) -> i32 {
        if mv == Move::RESIGN || self.cells[mv.to as usize] == EMPTY {
            return 0;
        }
        let victim = color(self.cells[mv.to as usize]) as usize;
        let taken = i32::from(self.status.captures[self.side as usize]);
        1000 + 1000 * taken + 300 * (ARMY as i32 - i32::from(self.status.counts[victim]))
    }
    fn captures_from(&self, mv: Move, seat: u8) -> bool {
        self.armies[seat as usize] & BIT[mv.to as usize] != 0
    }
    fn quiet(&self, mv: Move) -> bool {
        mv != Move::RESIGN && self.cells[mv.to as usize] == EMPTY
    }
    fn history_key(&self, mv: Move) -> u32 {
        let cell = u32::from(self.cells[mv.from() as usize]);
        (cell * SQUARES as u32 + u32::from(mv.from())) * SQUARES as u32 + u32::from(mv.to)
    }

    fn standing(&self, seat: u8) -> i32 {
        let status = &self.status;
        standing(status.counts[seat as usize], status.captures[seat as usize])
    }

    fn handmade_score(&self, seat: u8) -> i32 {
        let mut others = 0;
        let mut count = 0;
        for other in 0..4 {
            if other != seat && self.live & seat_bit(other) != 0 {
                others += self.standing(other);
                count += 1;
            }
        }
        let (high, low) = self.status.open_ranks();
        let expected = expected_rank(high, low);
        let own = self.armies[seat as usize];
        let mut contact = 0;
        for from in squares(own) {
            let cell = self.cells[from as usize];
            contact += CONTACT_VALUES[contact_of(from, cell, &self.armies, &self.numbers)];
        }
        expected + self.standing(seat) - others / count.max(1) + contact
    }
}

#[cfg(test)]
#[path = "number_tests.rs"]
mod tests;
