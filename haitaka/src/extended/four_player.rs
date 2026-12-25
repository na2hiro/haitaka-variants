//! The four directional armies use Shogitter's direction IDs, including on the wire.
use super::{MATE, Outcome, PieceDef, PlacedPiece, RuleState, SHO_PIECES, mix64};
use haitaka_types::fixed_bitboard::{MultiBitBoard, SquareSet};
use instant::Instant;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};

pub mod nnue;
mod search;

pub const RULE_ID: u32 = if cfg!(feature = "yonin-doubles") {
    118
} else if cfg!(feature = "yonin-true-doubles") {
    124
} else if cfg!(feature = "goban-yonin-shogi") {
    169
} else {
    27
};
pub const NAME: &str = match RULE_ID {
    118 => "yonin-doubles",
    124 => "yonin-true-doubles",
    169 => "goban-yonin-shogi",
    _ => "yonin-shogi",
};
const CROSS: bool = RULE_ID == 169;
const FIRST_MATE: bool = RULE_ID == 118;
const GHOSTS: bool = RULE_ID == 124;
pub const TEAMS: bool = FIRST_MATE || GHOSTS;
pub const CANDIDATE_SEATS: &[u8] = if TEAMS { &[0, 2] } else { &[0, 1, 2, 3] };
const SIZE: usize = if CROSS { 27 } else { 9 };
const SQUARES: usize = if CROSS { 405 } else { 81 };
const WORDS: usize = SQUARES.div_ceil(64);
type Bits = MultiBitBoard<WORDS, SQUARES>;

fn squares(mut bits: Bits) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || bits.pop_first())
}
type Square = u16;
const OFF: Square = u16::MAX;
const EMPTY: u8 = u8::MAX;
const PAWN: u8 = 0;
const KING: u8 = 7;
const GHOST: u8 = 14;
const DROP: u16 = 1 << 15;
const PROMOTE: u16 = 1 << 14;
const HAND_KINDS: usize = 8;
const NEXT: [u8; 4] = [2, 3, 1, 0];
const PIECES: [&str; 15] = [
    "aa", "ab", "ac", "ad", "af", "ag", "ae", "ah", "ai", "aj", "ak", "al", "am", "an", "yz",
];
const INVENTORY: [u8; 8] = if CROSS {
    [36, 8, 8, 8, 4, 4, 8, 4]
} else {
    [12, 0, 0, 8, 0, 4, 8, 4]
};

fn def(piece: u8) -> &'static PieceDef {
    &SHO_PIECES[piece as usize]
}

const fn seat_bit(seat: u8) -> u8 {
    1 << seat
}

pub const fn same_side(a: u8, b: u8) -> bool {
    if TEAMS { a / 2 == b / 2 } else { a == b }
}

fn rotate(x: isize, y: isize, seat: u8) -> (isize, isize) {
    match seat {
        0 => (x, y),
        1 => (-x, -y),
        2 => (y, -x),
        _ => (-y, x),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    source: u16,
    to: Square,
}
impl Move {
    /// Singles: the side to move gives up and its king becomes an uraou. The
    /// only choice without a legal move, and allowed at any time in a history.
    pub const RESIGN: Self = Self {
        source: DROP | 0xff,
        to: OFF,
    };
    fn board(from: Square, to: Square, promotion: bool) -> Self {
        Self {
            source: from | if promotion { PROMOTE } else { 0 },
            to,
        }
    }
    fn drop(piece: u8, to: Square) -> Self {
        Self {
            source: DROP | u16::from(piece),
            to,
        }
    }
    fn from(self) -> Option<Square> {
        self.drop_piece()
            .is_none()
            .then_some(self.source & !PROMOTE)
    }
    fn drop_piece(self) -> Option<u8> {
        (self.source & DROP != 0).then_some(self.source as u8)
    }
    fn promotes(self) -> bool {
        self.source & PROMOTE != 0
    }
    fn wire(self) -> WireMove {
        if self == Self::RESIGN {
            return WireMove::Resign { schema_version: 3 };
        }
        let geometry = geometry();
        let to = geometry.coords[self.to as usize];
        if let Some(from) = self.from() {
            WireMove::Move {
                schema_version: 3,
                from: geometry.coords[from as usize],
                path: [to],
                promotion: self.promotes(),
            }
        } else {
            WireMove::Drop {
                schema_version: 3,
                to,
                piece: PIECES[self.drop_piece().unwrap() as usize].into(),
                color: None,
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
    Drop {
        schema_version: u8,
        to: [u16; 2],
        piece: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<u8>,
    },
    Resign {
        schema_version: u8,
    },
}
impl WireMove {
    fn internal(self, seat: u8) -> Result<Move, String> {
        let at = |coord| geometry().index(coord).ok_or("square outside the board");
        match self {
            Self::Move {
                schema_version: 3,
                from,
                path: [to],
                promotion,
            } => Ok(Move::board(at(from)?, at(to)?, promotion)),
            Self::Drop {
                schema_version: 3,
                to,
                piece,
                color,
            } => {
                if color.is_some_and(|color| color != seat) {
                    return Err("a drop must use the side to move's reserve".into());
                }
                let piece = PIECES[..HAND_KINDS]
                    .iter()
                    .position(|&id| id == piece)
                    .ok_or("unknown drop piece")?;
                Ok(Move::drop(piece as u8, at(to)?))
            }
            Self::Resign { schema_version: 3 } if TEAMS => {
                Err("resigning alone is only supported in singles".into())
            }
            Self::Resign { schema_version: 3 } => Ok(Move::RESIGN),
            _ => Err("unsupported move schemaVersion".into()),
        }
    }
}

#[derive(Default)]
struct Attacks {
    steps: Vec<Square>,
    rays: Vec<Vec<Square>>,
}

#[derive(Clone, Copy)]
struct ReverseRay {
    squares: Bits,
    adjacent: Square,
    increasing: bool,
    steps: u64,
    sliders: u64,
}

struct RoyalAttacks {
    rays: [ReverseRay; 8],
    knights: Vec<(Square, u64)>,
    influence: Bits,
}

struct Geometry {
    index: [[Square; SIZE]; SIZE],
    coords: [[u16; 2]; SQUARES],
    rotated: [[Square; SQUARES]; 4],
    attacks: Vec<Attacks>,
    royal: Vec<RoyalAttacks>,
    promotion: [Bits; 4],
    live: [[Bits; HAND_KINDS]; 4],
    files: [[u8; SQUARES]; 4],
    keys: Vec<u64>,
}

fn geometry() -> &'static Geometry {
    static GEOMETRY: OnceLock<Geometry> = OnceLock::new();
    GEOMETRY.get_or_init(Geometry::new)
}

impl Geometry {
    fn index(&self, [x, y]: [u16; 2]) -> Option<Square> {
        let square = *self
            .index
            .get(usize::from(x.checked_sub(1)?))?
            .get(usize::from(y.checked_sub(1)?))?;
        (square != OFF).then_some(square)
    }

    fn new() -> Self {
        let mut geo = Self {
            index: [[OFF; SIZE]; SIZE],
            coords: [[0; 2]; SQUARES],
            rotated: [[0; SQUARES]; 4],
            attacks: (0..4 * PIECES.len() * SQUARES)
                .map(|_| Attacks::default())
                .collect(),
            royal: Vec::with_capacity(SQUARES),
            promotion: [Bits::EMPTY; 4],
            live: [[Bits::EMPTY; HAND_KINDS]; 4],
            files: [[0; SQUARES]; 4],
            keys: (0..4 * PIECES.len() * SQUARES)
                .map(|i| mix64(i as u64))
                .collect(),
        };
        let mut square = 0;
        for x in 0..SIZE {
            for y in 0..SIZE {
                if !CROSS || x / 9 == 1 || y / 9 == 1 {
                    geo.index[x][y] = square as Square;
                    geo.coords[square] = [x as u16 + 1, y as u16 + 1];
                    square += 1;
                }
            }
        }
        for (from, [x, y]) in geo.coords.into_iter().enumerate() {
            let center = SIZE as isize / 2 + 1;
            for seat in 0..4u8 {
                let (dx, dy) = rotate(x as isize - center, y as isize - center, seat);
                let rotated = geo
                    .index([(center + dx) as u16, (center + dy) as u16])
                    .unwrap();
                geo.rotated[seat as usize][from] = rotated;
                // Rotate into the army's own file/rank frame.
                let inverse = [0, 1, 3, 2][seat as usize];
                let (fx, fy) = rotate(x as isize - center, y as isize - center, inverse);
                geo.files[seat as usize][from] = (center + fx - 1) as u8;
                if center + fy <= if CROSS { 18 } else { 3 } {
                    geo.promotion[seat as usize].insert(from);
                }
                for piece in 0..GHOST {
                    let def = def(piece);
                    let offset = |dx: isize, dy: isize, n: isize| {
                        let (dx, dy) = rotate(dx, dy, seat);
                        geo.index([(x as isize + dx * n) as u16, (y as isize + dy * n) as u16])
                    };
                    let steps: Vec<_> = def
                        .steps
                        .iter()
                        .filter_map(|&(dx, dy)| offset(dx, dy, 1))
                        .collect();
                    let rays: Vec<Vec<_>> = def
                        .rays
                        .iter()
                        .map(|&(dx, dy)| (1..).map_while(|n| offset(dx, dy, n)).collect())
                        .filter(|ray: &Vec<_>| !ray.is_empty())
                        .collect();
                    if (piece as usize) < HAND_KINDS
                        && (!steps.is_empty() || !rays.is_empty() || def.dead_ranks == 0)
                    {
                        geo.live[seat as usize][piece as usize].insert(from);
                    }
                    geo.attacks[pack(seat, piece) as usize * SQUARES + from] =
                        Attacks { steps, rays };
                }
            }
        }
        for (square, [x, y]) in geo.coords.into_iter().enumerate() {
            let offset =
                |dx, dy, n| geo.index([(x as isize + dx * n) as u16, (y as isize + dy * n) as u16]);
            let mut influence = Bits::EMPTY.with(square);
            let attackers = |dx: isize, dy: isize, sliding: bool| {
                let mut mask = 0;
                for seat in 0..4 {
                    for piece in 0..GHOST {
                        let def = def(piece);
                        let vectors = if sliding { def.rays } else { def.steps };
                        if vectors
                            .iter()
                            .any(|&(a, b)| rotate(a, b, seat) == (-dx, -dy))
                        {
                            mask |= 1u64 << pack(seat, piece);
                        }
                    }
                }
                mask
            };
            let rays = std::array::from_fn(|i| {
                let (dx, dy) = super::KING[i];
                let mut ray = Bits::EMPTY;
                for to in (1..).map_while(|n| offset(dx, dy, n)) {
                    ray.insert(to as usize);
                }
                influence = influence.union(ray);
                ReverseRay {
                    squares: ray,
                    adjacent: offset(dx, dy, 1).unwrap_or(OFF),
                    increasing: dx > 0 || (dx == 0 && dy > 0),
                    steps: attackers(dx, dy, false),
                    sliders: attackers(dx, dy, true),
                }
            });
            let mut knights = Vec::new();
            if CROSS {
                for (dx, dy) in [
                    (1, 2),
                    (-1, 2),
                    (1, -2),
                    (-1, -2),
                    (2, 1),
                    (2, -1),
                    (-2, 1),
                    (-2, -1),
                ] {
                    if let Some(from) = offset(dx, dy, 1) {
                        knights.push((from, attackers(dx, dy, false)));
                        influence.insert(from as usize);
                    }
                }
            }
            geo.royal.push(RoyalAttacks {
                rays,
                knights,
                influence,
            });
        }
        geo
    }
    fn attacks(&self, cell: u8, from: Square) -> &Attacks {
        &self.attacks[cell as usize * SQUARES + from as usize]
    }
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

#[derive(Clone, PartialEq, Eq)]
pub struct Position {
    cells: [u8; SQUARES],
    armies: [Bits; 4],
    occupied: Bits,
    kings: [[Square; 4]; 4],
    royals: u8,
    ghost_counts: [u8; 4],
    dormant: u8,
    hands: [[u8; HAND_KINDS]; 4],
    material: [i32; 4],
    forces: [u8; 4],
    side: u8,
    checks: u8,
    key: u64,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WirePosition {
    side_to_move: u8,
    pieces: Vec<PlacedPiece>,
    hands: [BTreeMap<String, u8>; 4],
    #[serde(default)]
    state: RuleState,
}

impl Position {
    fn empty(side: u8) -> Self {
        Self {
            cells: [EMPTY; SQUARES],
            armies: [Bits::EMPTY; 4],
            occupied: Bits::EMPTY,
            kings: [[OFF; 4]; 4],
            royals: 0,
            ghost_counts: [0; 4],
            dormant: 0,
            hands: [[0; HAND_KINDS]; 4],
            material: [0; 4],
            forces: [0; 4],
            side,
            checks: 0,
            key: 0,
        }
    }

    fn start() -> Self {
        let mut position = Self::empty(0);
        let mut army = Vec::new();
        if CROSS {
            for (file, piece) in [1, 2, 3, 6, KING, 6, 3, 2, 1].into_iter().enumerate() {
                army.push(([file as u16 + 10, 27], piece));
                army.push(([file as u16 + 10, 25], PAWN));
            }
            army.extend([([11, 26], 5), ([17, 26], 4)]);
        } else {
            for (file, piece) in [3, 6, KING, 6, 3].into_iter().enumerate() {
                army.push(([file as u16 + 3, 9], piece));
            }
            army.extend([([4, 8], PAWN), ([6, 8], PAWN), ([5, 7], PAWN), ([5, 8], 5)]);
        }
        let geo = geometry();
        for (at, piece) in army {
            let origin = geo.index(at).unwrap() as usize;
            for seat in 0..4 {
                position.set(geo.rotated[seat as usize][origin], pack(seat, piece));
            }
        }
        position
    }

    fn from_wire(wire: WirePosition) -> Result<Self, String> {
        if wire.side_to_move >= 4 {
            return Err("sideToMove must be a direction from 0 to 3".into());
        }
        let mut position = Self::empty(wire.side_to_move);
        let mut inventory = [0u16; 8];
        for p in wire.pieces {
            let square = geometry().index(p.at).ok_or("piece outside the board")?;
            let piece = PIECES
                .iter()
                .position(|&id| id == p.piece)
                .ok_or("unknown piece")? as u8;
            if p.color >= 4 || position.cells[square as usize] != EMPTY {
                return Err("invalid color or duplicate square".into());
            }
            let base = if piece == GHOST {
                KING
            } else {
                def(piece).base as u8
            };
            inventory[base as usize] += 1;
            if inventory[base as usize] > u16::from(INVENTORY[base as usize]) {
                return Err("piece count exceeds the rule inventory".into());
            }
            position.set(square, pack(p.color, piece));
        }
        for (seat, hand) in wire.hands.into_iter().enumerate() {
            for (id, count) in hand {
                let piece = PIECES[..HAND_KINDS]
                    .iter()
                    .position(|&p| p == id)
                    .ok_or("invalid reserve piece")?;
                inventory[piece] += u16::from(count);
                if inventory[piece] > u16::from(INVENTORY[piece]) {
                    return Err("piece count exceeds the rule inventory".into());
                }
                position.set_hand(seat as u8, piece as u8, count);
            }
        }
        position.checks = position.all_checks();
        if position.outcome() == Outcome::ONGOING
            && position.playing() & seat_bit(position.side) == 0
        {
            return Err("the side to move cannot participate".into());
        }
        Ok(position)
    }

    pub fn to_wire(&self) -> WirePosition {
        let pieces = squares(self.occupied)
            .map(|square| {
                let cell = self.cells[square];
                PlacedPiece {
                    at: geometry().coords[square],
                    color: color(cell),
                    piece: PIECES[kind(cell) as usize].into(),
                }
            })
            .collect();
        let hands = std::array::from_fn(|seat| {
            self.hands[seat]
                .iter()
                .enumerate()
                .filter(|&(_, &n)| n > 0)
                .map(|(p, &n)| (PIECES[p].into(), n))
                .collect()
        });
        WirePosition {
            side_to_move: self.side,
            pieces,
            hands,
            state: RuleState {},
        }
    }

    fn set(&mut self, square: Square, cell: u8) {
        let square = square as usize;
        let old = self.cells[square];
        self.cells[square] = cell;
        if old != EMPTY {
            let seat = color(old) as usize;
            self.armies[seat].remove(square);
            self.key ^= geometry().keys[old as usize * SQUARES + square];
            self.material[seat] -= material(old);
            if GHOSTS {
                self.forces[seat] -= 1;
            }
            match kind(old) {
                KING => {
                    let kings = &mut self.kings[seat];
                    let index = kings.iter().position(|&at| at == square as Square).unwrap();
                    kings.copy_within(index + 1.., index);
                    kings[3] = OFF;
                    if index == 0 && kings[0] == OFF {
                        self.royals &= !(1 << seat);
                    }
                }
                GHOST => {
                    self.ghost_counts[seat] -= 1;
                    if self.ghost_counts[seat] == 0 {
                        self.dormant &= !(1 << seat);
                    }
                }
                _ => {}
            }
            if cell == EMPTY {
                self.occupied.remove(square);
            }
        }
        if cell != EMPTY {
            let seat = color(cell) as usize;
            self.armies[seat].insert(square);
            self.key ^= geometry().keys[cell as usize * SQUARES + square];
            self.material[seat] += material(cell);
            if GHOSTS {
                self.forces[seat] += 1;
            }
            match kind(cell) {
                KING => {
                    let kings = &mut self.kings[seat];
                    let index = kings.partition_point(|&at| at < square as Square);
                    kings.copy_within(index..3, index + 1);
                    kings[index] = square as Square;
                    self.royals |= 1 << seat;
                }
                GHOST => {
                    self.ghost_counts[seat] += 1;
                    self.dormant |= 1 << seat;
                }
                _ => {}
            }
            if old == EMPTY {
                self.occupied.insert(square);
            }
        }
    }
    fn set_hand(&mut self, seat: u8, piece: u8, count: u8) {
        let old = &mut self.hands[seat as usize][piece as usize];
        let key = |n: u8| {
            if n == 0 {
                0
            } else {
                mix64((1 << 20) + (u64::from(seat) << 12) + (u64::from(piece) << 8) + u64::from(n))
            }
        };
        self.key ^= key(*old) ^ key(count);
        self.material[seat as usize] +=
            (i32::from(count) - i32::from(*old)) * material(pack(seat, piece));
        if GHOSTS {
            self.forces[seat as usize] = self.forces[seat as usize] - *old + count;
        }
        *old = count;
    }
    fn playing(&self) -> u8 {
        if GHOSTS {
            // An uraou can still play when its army has another piece.
            (0..4).fold(0, |mask, seat| {
                mask | (u8::from(self.forces[seat] > 1) << seat)
            })
        } else {
            self.royals
        }
    }

    fn outcome(&self) -> Outcome {
        let alive = self.royals;
        if TEAMS {
            let south_north = (alive & 3).count_ones();
            let east_west = (alive >> 2).count_ones();
            let required = if FIRST_MATE { 2 } else { 1 };
            match (south_north >= required, east_west >= required) {
                (true, true) => Outcome::ONGOING,
                (true, false) => Outcome::win(0),
                (false, true) => Outcome::win(2),
                _ => Outcome::DRAW,
            }
        } else {
            match alive.count_ones() {
                0 => Outcome::DRAW,
                1 => Outcome::win(alive.trailing_zeros() as u8),
                _ => Outcome::ONGOING,
            }
        }
    }

    /// `outcome`, for a position reached for the `count`th time in the game. As
    /// in Shogitter, continuous checks do not lose with four seats.
    fn outcome_after(&self, count: usize) -> Outcome {
        match self.outcome() {
            Outcome::ONGOING if count >= 4 => Outcome::DRAW,
            outcome => outcome,
        }
    }

    /// Shogitter counts a repetition when the same seat moved into the position.
    fn repetition_key(&self, mover: u8) -> u64 {
        mix64(self.key ^ ((u64::from(mover) + 1) << 40))
    }

    #[inline(never)]
    fn attacked(&self, seat: u8) -> bool {
        let friendly = if FIRST_MATE {
            3 << (seat & 2)
        } else {
            seat_bit(seat)
        };
        let active = if GHOSTS { 15 } else { 15 & !self.dormant };
        let enemies = u64::from(active & !friendly) * 0x1111_1111_1111_1111;
        self.kings[seat as usize]
            .iter()
            .take_while(|&&to| to != OFF)
            .any(|&to| self.king_attacked(to, enemies))
    }

    #[inline(never)]
    fn king_attacked(&self, to: Square, enemies: u64) -> bool {
        let attacks = &geometry().royal[to as usize];
        for ray in &attacks.rays {
            let blockers = ray.squares.intersection(self.occupied);
            let from = if ray.increasing {
                blockers.first()
            } else {
                blockers.last()
            };
            if let Some(from) = from {
                let steps = if from == ray.adjacent as usize {
                    ray.steps
                } else {
                    0
                };
                let cell = self.cells[from];
                if (ray.sliders | steps) & enemies & (1u64 << cell) != 0 {
                    return true;
                }
            }
        }
        for &(from, mask) in &attacks.knights {
            let cell = self.cells[from as usize];
            if cell != EMPTY && mask & enemies & (1u64 << cell) != 0 {
                return true;
            }
        }
        false
    }

    fn affects_king(&self, seat: u8, mv: Move) -> bool {
        self.kings[seat as usize]
            .iter()
            .take_while(|&&king| king != OFF)
            .any(|&king| {
                let influence = geometry().royal[king as usize].influence;
                influence.contains(mv.to as usize)
                    || mv
                        .from()
                        .is_some_and(|from| influence.contains(from as usize))
            })
    }

    fn would_leave_in_check(&mut self, seat: u8, mv: Move) -> bool {
        if mv.drop_piece() != Some(KING) && !self.affects_king(seat, mv) {
            return self.checks & seat_bit(seat) != 0;
        }
        let undo = self.apply_board(mv, seat);
        let attacked = self.attacked(seat);
        self.revert_board(mv, seat, undo);
        attacked
    }

    fn all_checks(&self) -> u8 {
        (0..4).fold(0, |mask, seat| {
            mask | (u8::from(self.attacked(seat)) << seat)
        })
    }

    fn for_pseudo(&self, seat: u8, tactical: bool, mut visit: impl FnMut(Move) -> bool) -> bool {
        let geo = geometry();
        let allowed = |target: u8| {
            target == EMPTY
                || (color(target) != seat
                    && kind(target) != GHOST
                    && !(FIRST_MATE && same_side(color(target), seat)))
        };
        let mut board_move = |from: Square, to: Square, piece: u8, target: u8| {
            let can_promote = def(piece).promotion.is_some()
                && (geo.promotion[seat as usize].contains(from as usize)
                    || geo.promotion[seat as usize].contains(to as usize));
            let forced = (piece as usize) < HAND_KINDS
                && !geo.live[seat as usize][piece as usize].contains(to as usize);
            (can_promote && visit(Move::board(from, to, true)))
                || (!forced
                    && (!tactical || target != EMPTY)
                    && visit(Move::board(from, to, false)))
        };
        for from in squares(self.armies[seat as usize]) {
            let cell = self.cells[from];
            let attacks = geo.attacks(cell, from as Square);
            for &to in &attacks.steps {
                let target = self.cells[to as usize];
                if allowed(target) && board_move(from as Square, to, kind(cell), target) {
                    return true;
                }
            }
            for ray in &attacks.rays {
                for &to in ray {
                    let target = self.cells[to as usize];
                    if allowed(target) && board_move(from as Square, to, kind(cell), target) {
                        return true;
                    }
                    if target != EMPTY {
                        break;
                    }
                }
            }
        }
        if tactical {
            return false;
        }
        let mut pawn_files = 0u32;
        if self.hands[seat as usize][PAWN as usize] != 0 {
            for from in squares(self.armies[seat as usize]) {
                if kind(self.cells[from]) == PAWN {
                    pawn_files |= 1 << geo.files[seat as usize][from];
                }
            }
        }
        for (piece, &count) in self.hands[seat as usize].iter().enumerate() {
            if count == 0 {
                continue;
            }
            for to in
                squares(geo.live[seat as usize][piece].intersection(self.occupied.complement()))
            {
                if piece as u8 == PAWN && pawn_files & (1 << geo.files[seat as usize][to]) != 0 {
                    continue;
                }
                if visit(Move::drop(piece as u8, to as Square)) {
                    return true;
                }
            }
        }
        false
    }

    fn apply_board(&mut self, mv: Move, seat: u8) -> (u8, u8) {
        let target = self.cells[mv.to as usize];
        let cell = if let Some(from) = mv.from() {
            let cell = self.cells[from as usize];
            self.set(from, EMPTY);
            if target != EMPTY {
                let base = def(kind(target)).base as u8;
                self.set_hand(seat, base, self.hands[seat as usize][base as usize] + 1);
            }
            cell
        } else {
            let piece = mv.drop_piece().unwrap();
            self.set_hand(seat, piece, self.hands[seat as usize][piece as usize] - 1);
            pack(seat, piece)
        };
        let moved = if mv.promotes() {
            pack(seat, def(kind(cell)).promotion.unwrap().0 as u8)
        } else {
            cell
        };
        self.set(mv.to, moved);
        (cell, target)
    }
    fn revert_board(&mut self, mv: Move, seat: u8, (cell, target): (u8, u8)) {
        self.set(mv.to, target);
        if let Some(from) = mv.from() {
            self.set(from, cell);
            if target != EMPTY {
                let base = def(kind(target)).base as u8;
                self.set_hand(seat, base, self.hands[seat as usize][base as usize] - 1);
            }
        } else {
            let piece = mv.drop_piece().unwrap();
            self.set_hand(seat, piece, self.hands[seat as usize][piece as usize] + 1);
        }
    }

    fn pawn_hits_ghost(&self, mv: Move, seat: u8) -> bool {
        !FIRST_MATE
            && mv.drop_piece() == Some(PAWN)
            && geometry()
                .attacks(pack(seat, PAWN), mv.to)
                .steps
                .first()
                .is_some_and(|&to| kind(self.cells[to as usize]) == GHOST)
    }

    fn evasion(&self, seat: u8) -> bool {
        let mut trial = self.clone();
        trial.side = seat;
        self.for_pseudo(seat, false, |mv| {
            if mv.drop_piece() == Some(PAWN) {
                // A pawn drop that counters check must still pass the mate rule.
                if let Some(undo) = trial.push(mv) {
                    trial.pop(mv, undo);
                    return true;
                }
                return false;
            }
            !trial.would_leave_in_check(seat, mv)
        })
    }

    fn resign(&mut self) -> Undo {
        let seat = self.side;
        let undo = Undo {
            seat,
            checks: self.checks,
            cells: (EMPTY, EMPTY),
            flipped: self.kings[seat as usize],
        };
        for square in undo.flipped.into_iter().take_while(|&square| square != OFF) {
            self.set(square, pack(seat, GHOST));
        }
        // An uraou's army stops attacking, so no other seat can become mated.
        self.checks = self.all_checks();
        self.pass_turn(seat);
        undo
    }

    fn pass_turn(&mut self, seat: u8) {
        let playing = self.playing();
        let candidates = playing & self.checks;
        self.side = clockwise(seat, if candidates == 0 { playing } else { candidates })
            .next()
            .unwrap_or(seat);
    }

    fn push(&mut self, mv: Move) -> Option<Undo> {
        if mv == Move::RESIGN {
            return Some(self.resign());
        }
        let seat = self.side;
        if self.pawn_hits_ghost(mv, seat) {
            return None;
        }
        let mut undo = Undo {
            seat,
            checks: self.checks,
            cells: self.apply_board(mv, seat),
            flipped: [OFF; 4],
        };
        let captured_king = undo.cells.1 != EMPTY && kind(undo.cells.1) == KING;
        let moved_king = kind(undo.cells.0) == KING;
        let mut checks = undo.checks & self.royals;
        for direction in 0..4 {
            if captured_king
                || (direction == seat && moved_king)
                || self.affects_king(direction, mv)
            {
                let bit = seat_bit(direction);
                checks = (checks & !bit) | (u8::from(self.attacked(direction)) << direction);
            }
        }
        if checks & seat_bit(seat) != 0 {
            self.revert_board(mv, seat, undo.cells);
            return None;
        }
        self.checks = checks;
        let mut flip_count = 0;
        for checked in clockwise(seat, checks) {
            if self.checks & seat_bit(checked) == 0 || self.evasion(checked) {
                break;
            }
            if mv.drop_piece() == Some(PAWN) {
                self.pop(mv, undo);
                return None;
            }
            let kings = self.kings[checked as usize];
            for square in kings.into_iter().take_while(|&square| square != OFF) {
                self.set(square, pack(checked, GHOST));
                undo.flipped[flip_count] = square;
                flip_count += 1;
            }
            self.checks = self.all_checks();
            if FIRST_MATE {
                break;
            }
        }
        self.pass_turn(seat);
        Some(undo)
    }
    fn pop(&mut self, mv: Move, undo: Undo) {
        self.side = undo.seat;
        self.checks = undo.checks;
        for square in undo.flipped.into_iter().take_while(|&square| square != OFF) {
            let seat = color(self.cells[square as usize]);
            self.set(square, pack(seat, KING));
        }
        if mv != Move::RESIGN {
            self.revert_board(mv, undo.seat, undo.cells);
        }
    }
    fn capture_value(&self, mv: Move) -> i32 {
        if mv == Move::RESIGN {
            return 0;
        }
        let target = self.cells[mv.to as usize];
        if target == EMPTY {
            0
        } else {
            def(kind(target)).value
        }
    }

    fn moves(
        &self,
        tactical: bool,
        limit: usize,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<Move>> {
        let mut moves = Vec::new();
        let mut trial = self.clone();
        let mut stopped = stop();
        if !stopped {
            self.for_pseudo(self.side, tactical, |mv| {
                let legal = if mv.drop_piece() == Some(PAWN) {
                    if let Some(undo) = trial.push(mv) {
                        trial.pop(mv, undo);
                        true
                    } else {
                        false
                    }
                } else {
                    !trial.would_leave_in_check(self.side, mv)
                };
                if legal {
                    moves.push(mv);
                }
                stopped = stop();
                stopped || moves.len() >= limit
            });
        }
        (!stopped).then_some(moves)
    }
}

#[derive(Clone, Copy)]
struct Undo {
    seat: u8,
    checks: u8,
    cells: (u8, u8),
    flipped: [Square; 4],
}

fn clockwise(seat: u8, mask: u8) -> impl Iterator<Item = u8> {
    let a = NEXT[seat as usize];
    let b = seat ^ 1;
    let c = a ^ 1;
    [a, b, c, seat]
        .into_iter()
        .filter(move |&s| mask & seat_bit(s) != 0)
}

fn material(cell: u8) -> i32 {
    match kind(cell) {
        GHOST => 0,
        KING => 2200,
        piece => def(piece).value,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema_version: u8,
    rule_id: u32,
    position: WirePosition,
    history: Option<WireHistory>,
    pending: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireHistory {
    initial: WirePosition,
    moves: Vec<WireMove>,
}

#[derive(Clone)]
pub struct Game {
    initial: Position,
    position: Position,
    played: Vec<Move>,
    eliminated: Vec<u8>,
    context: u64,
    /// Every position reached so far, as `repetition_key`s.
    reached: Vec<u64>,
}

impl Game {
    pub fn start() -> Self {
        Self::root(Position::start())
    }
    fn root(position: Position) -> Self {
        let context = mix64(position.key ^ u64::from(position.side));
        let mover = NEXT.iter().position(|&next| next == position.side).unwrap() as u8;
        Self {
            initial: position.clone(),
            reached: vec![position.repetition_key(mover)],
            position,
            played: Vec::new(),
            eliminated: Vec::new(),
            context,
        }
    }
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: Request = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != 3 || req.rule_id != RULE_ID {
            return Err("unsupported schemaVersion or ruleId".into());
        }
        if req.pending.is_some() {
            return Err("four-player rules have no pending action".into());
        }
        let current = Position::from_wire(req.position)?;
        let Some(history) = req.history else {
            return Ok(Self::root(current));
        };
        let mut game = Self::root(Position::from_wire(history.initial)?);
        for mv in history.moves {
            game.play(mv.internal(game.side_to_move())?)?;
        }
        if game.position != current {
            return Err("history must end at position".into());
        }
        Ok(game)
    }
    pub fn current(&self) -> &Position {
        &self.position
    }
    pub fn side_to_move(&self) -> u8 {
        self.position.side
    }
    pub fn position_hash(&self) -> u64 {
        mix64(self.position.key ^ ((u64::from(self.position.side) + 1) << 32))
    }
    pub fn context_key(&self) -> u64 {
        self.context
    }
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "schemaVersion": 3, "ruleId": RULE_ID, "position": self.position.to_wire(),
            "history": WireHistory { initial: self.initial.to_wire(), moves: self.played.iter().map(|m| m.wire()).collect() },
        }).to_string()
    }
    pub fn outcome(&self) -> Outcome {
        let last = self.reached.last().unwrap();
        let count = self.reached.iter().filter(|&key| key == last).count();
        self.position.outcome_after(count)
    }
    fn outcome_json(&self) -> serde_json::Value {
        let outcome = self.outcome();
        let mut json = serde_json::to_value(outcome).unwrap();
        if let Some(winner) = outcome.winner {
            if TEAMS {
                json["winners"] = serde_json::json!([winner, winner ^ 1]);
            } else if self.eliminated.len() == 3 {
                let ranking: Vec<_> = std::iter::once(winner)
                    .chain(self.eliminated.iter().rev().copied())
                    .collect();
                json["ranking"] = serde_json::json!(ranking);
            }
        }
        json
    }
    pub fn moves(&self) -> Vec<Move> {
        if self.outcome() != Outcome::ONGOING {
            return Vec::new();
        }
        self.position
            .moves(false, usize::MAX, &mut || false)
            .unwrap()
    }
    pub fn can_capture(&self) -> bool {
        self.moves()
            .into_iter()
            .any(|mv| self.position.capture_value(mv) != 0)
    }
    pub fn play(&mut self, mv: Move) -> Result<(), String> {
        if self.outcome() != Outcome::ONGOING
            || !(!TEAMS && mv == Move::RESIGN
                || self
                    .position
                    .for_pseudo(self.position.side, false, |legal| legal == mv))
        {
            return Err("illegal move".into());
        }
        let prior = self.position.royals;
        let undo = self.position.push(mv).ok_or("illegal move")?;
        self.eliminated
            .extend(clockwise(undo.seat, prior & !self.position.royals));
        self.played.push(mv);
        self.reached.push(self.position.repetition_key(undo.seat));
        self.context = self.context.rotate_left(7) ^ self.position_hash();
        Ok(())
    }

    pub fn perft(&mut self, depth: u8) -> u64 {
        fn count(position: &mut Position, depth: u8) -> u64 {
            if depth == 0 {
                return 1;
            }
            if position.outcome() != Outcome::ONGOING {
                return 0;
            }
            let mut pseudo = Vec::new();
            position.for_pseudo(position.side, false, |mv| {
                pseudo.push(mv);
                false
            });
            let mut nodes = 0;
            for mv in pseudo {
                if let Some(undo) = position.push(mv) {
                    nodes += count(position, depth - 1);
                    position.pop(mv, undo);
                }
            }
            nodes
        }
        count(&mut self.position, depth)
    }
}

pub mod compiled {
    use super::*;
    pub use super::{Game as CompiledGame, NAME, RULE_ID};

    pub const PROTOCOL: &str = "haitaka-json-v3";

    pub fn start_position_json() -> String {
        Game::start().to_json()
    }
    pub fn validate_position_json(json: &str) -> Result<String, String> {
        Ok(Game::parse(json)?.to_json())
    }
    pub fn inspect_json(json: &str) -> Result<String, String> {
        let game = Game::parse(json)?;
        Ok(serde_json::json!({
            "schemaVersion": 3, "positionHash": format!("{:016x}", game.position_hash()),
            "contextHash": format!("{:016x}", game.context_key()), "outcome": game.outcome_json(),
        })
        .to_string())
    }
    pub fn legal_moves_json(json: &str) -> Result<String, String> {
        serde_json::to_string(&Game::parse(json)?.moves()).map_err(|e| e.to_string())
    }
    pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
        let mut game = Game::parse(json)?;
        game.play(
            serde_json::from_str::<WireMove>(mv)
                .map_err(|e| e.to_string())?
                .internal(game.side_to_move())?,
        )?;
        Ok(game.to_json())
    }
    pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
        if depth > 4 {
            return Err("four-player perft depth must be <= 4".into());
        }
        let mut game = Game::parse(json)?;
        let start = Instant::now();
        let nodes = game.perft(depth);
        let ms = start.elapsed().as_secs_f64() * 1000.;
        Ok(serde_json::json!({"nodes":nodes, "elapsedMs":ms, "nps":(nodes as f64 * 1000. / ms.max(0.001)) as u64}).to_string())
    }
    pub fn search_json(json: &str, depth: u8, ms: u32, nodes: u32) -> Result<String, String> {
        Game::parse(json)?.search(depth, ms, nodes)?.to_json()
    }
}

#[cfg(test)]
mod tests;
