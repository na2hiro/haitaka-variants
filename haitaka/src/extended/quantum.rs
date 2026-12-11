//! Quantum shogi (Shogitter rule 108 and its handicap/pawn-fixed family).
//!
//! Every piece is a superposition of the eight unpromoted kinds, kept as an
//! 8-bit mask. A side's twenty pieces (its "world", which a piece keeps after
//! capture) must be assignable to kinds within the initial counts. After each
//! move the masks are made arc consistent with Hall's theorem over the 256
//! kind subsets; this reproduces Shogitter's `runQuantum` exactly (see
//! plans/quantum-shogi-engine.md). Because states are always arc consistent,
//! a move is legal iff the mover's narrowed mask is non-empty.
use super::search::SearchGame;
use super::{MATE, Outcome};
use instant::Instant;
use serde::{Deserialize, Serialize};

pub const PROTOCOL: &str = "haitaka-json-quantum-v1";
pub const NAME: &str = "quantum";
pub const RULE_ID: u32 = 108;
pub const SCHEMA: u8 = 1;

pub const KIND_NAMES: [&str; 8] = ["Fu", "Ky", "Ke", "Gi", "Ki", "Ka", "Hi", "Ou"];
pub const FU: u8 = 1 << 0;
pub const KY: u8 = 1 << 1;
pub const KE: u8 = 1 << 2;
pub const GI: u8 = 1 << 3;
pub const KI: u8 = 1 << 4;
pub const KA: u8 = 1 << 5;
pub const HI: u8 = 1 << 6;
pub const OU: u8 = 1 << 7;
pub const MAX_PIECES: usize = 20;
const NONE: u8 = 0xff;
const HAND: u8 = 0xff;

// ---------------------------------------------------------------- collapse

/// `caps[S]`: how many pieces of a world can be a kind in subset `S`.
pub const fn caps_of(counts: [u8; 8]) -> [u8; 256] {
    let mut caps = [0u8; 256];
    let mut s = 0;
    while s < 256 {
        let mut i = 0;
        while i < 8 {
            if s & (1 << i) != 0 {
                caps[s] += counts[i];
            }
            i += 1;
        }
        s += 1;
    }
    caps
}

/// Arc consistency for "pieces -> kinds within capacities" (Hall's theorem).
///
/// The assignment exists iff for every kind subset `S` the pieces whose mask
/// lies inside `S` do not outnumber `caps[S]`. Kind `k` is impossible for a
/// piece with mask `m` iff some tight `S` (count == cap) contains `k` while
/// `m` sticks out of `S`. One pass suffices: removing unsupported kinds does
/// not change the set of assignments. Returns false on contradiction.
pub fn propagate(masks: &mut [u8], caps: &[u8; 256]) -> bool {
    let mut sub = [0u8; 256];
    for &m in masks.iter() {
        sub[m as usize] += 1;
    }
    if sub[0] > 0 {
        return false;
    }
    // Subset-sum (zeta) transform, branch-free strides.
    for i in 0..8 {
        let b = 1usize << i;
        let mut base = 0;
        while base < 256 {
            for j in base..base + b {
                sub[j + b] += sub[j];
            }
            base += 2 * b;
        }
    }
    let mut over = false;
    for s in 1..256 {
        over |= sub[s] > caps[s];
    }
    if over {
        return false;
    }
    let mut tight = [0u8; 256];
    let mut nt = 0;
    for s in 1..256 {
        tight[nt] = s as u8;
        nt += (sub[s] == caps[s]) as usize;
    }
    // Distinct masks are few; compute each one's forbidden kinds once.
    let mut seen = [0u8; MAX_PIECES];
    let mut forb = [0u8; MAX_PIECES];
    let mut ns = 0;
    for m in masks.iter_mut() {
        let f = match seen[..ns].iter().position(|&x| x == *m) {
            Some(j) => forb[j],
            None => {
                let mut f = 0;
                for &t in &tight[..nt] {
                    if *m & !t != 0 {
                        f |= t;
                    }
                }
                if ns < MAX_PIECES {
                    seen[ns] = *m;
                    forb[ns] = f;
                    ns += 1;
                }
                f
            }
        };
        *m &= !f;
    }
    true
}

// ------------------------------------------------------------------- rules

pub struct QRule {
    pub id: u32,
    pub counts: [[u8; 8]; 2],
    pub caps: [[u8; 256]; 2],
    pub all: [u8; 2],
    /// Missing white starting squares (handicap), `(x, y)`.
    pub holes: &'static [(u8, u8)],
    pub first: u8,
    pub pawn_fixed: bool,
}
const DEFAULT_COUNTS: [u8; 8] = [9, 2, 2, 2, 2, 1, 1, 1];
/// Kind index of the ordinary shogi start position for `color` at `(x, y)`.
const fn start_kind(color: u8, x: u8, y: u8) -> Option<usize> {
    let (x, y) = if color == 0 { (10 - x, 10 - y) } else { (x, y) };
    match y {
        1 => Some([1, 2, 3, 4, 7, 4, 3, 2, 1][(x - 1) as usize]),
        2 if x == 2 => Some(5),
        2 if x == 8 => Some(6),
        3 => Some(0),
        _ => None,
    }
}
const fn rule(id: u32, holes: &'static [(u8, u8)], first: u8, pawn_fixed: bool) -> QRule {
    let mut white = DEFAULT_COUNTS;
    let mut i = 0;
    while i < holes.len() {
        let (x, y) = holes[i];
        match start_kind(1, x, y) {
            Some(k) => white[k] -= 1,
            None => panic!("hole is not a starting square"),
        }
        i += 1;
    }
    let mut all = [0u8; 2];
    let mut k = 0;
    while k < 8 {
        if DEFAULT_COUNTS[k] > 0 {
            all[0] |= 1 << k;
        }
        if white[k] > 0 {
            all[1] |= 1 << k;
        }
        k += 1;
    }
    QRule {
        id,
        counts: [DEFAULT_COUNTS, white],
        caps: [caps_of(DEFAULT_COUNTS), caps_of(white)],
        all,
        holes,
        first,
        pawn_fixed,
    }
}
pub static RULES: [QRule; 12] = [
    rule(108, &[], 0, false),
    rule(129, &[(1, 1)], 1, false),
    rule(130, &[(2, 2)], 1, false),
    rule(131, &[(8, 2)], 1, false),
    rule(132, &[(8, 2), (1, 1)], 1, false),
    rule(133, &[(2, 2), (8, 2)], 1, false),
    rule(134, &[(1, 1), (9, 1), (2, 2), (8, 2)], 1, false),
    rule(
        135,
        &[(1, 1), (2, 1), (8, 1), (9, 1), (2, 2), (8, 2)],
        1,
        false,
    ),
    rule(
        136,
        &[
            (1, 1),
            (2, 1),
            (3, 1),
            (7, 1),
            (8, 1),
            (9, 1),
            (2, 2),
            (8, 2),
        ],
        1,
        false,
    ),
    rule(
        137,
        &[
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (6, 1),
            (7, 1),
            (8, 1),
            (9, 1),
            (2, 2),
            (8, 2),
        ],
        1,
        false,
    ),
    rule(157, &[(7, 1)], 1, false),
    rule(173, &[], 0, true),
];
pub fn rule_by_id(id: u32) -> Option<&'static QRule> {
    RULES.iter().find(|r| r.id == id)
}

// -------------------------------------------------------------- geometry

pub type Sq = u8;
#[inline]
pub const fn sq_of(x: u8, y: u8) -> Sq {
    (y - 1) * 9 + (x - 1)
}
#[inline]
pub const fn xy_of(sq: Sq) -> (u8, u8) {
    (sq % 9 + 1, sq / 9 + 1)
}
/// Rank counted from the far side of `owner` (1 = deepest).
#[inline]
const fn dan(sq: Sq, owner: u8) -> u8 {
    let y = sq / 9 + 1;
    if owner == 0 { y } else { 10 - y }
}
#[inline]
const fn vidx(dx: i8, dy: i8) -> usize {
    ((dy + 2) * 5 + (dx + 2)) as usize
}
const GOLD: [(i8, i8); 6] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (0, 1)];
const KING: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];
const DIAG: [(i8, i8); 4] = [(-1, -1), (1, -1), (-1, 1), (1, 1)];
const ORTH: [(i8, i8); 4] = [(0, -1), (-1, 0), (1, 0), (0, 1)];
/// The eight ray directions, indexed for slide bitmasks.
const DIRS: [(i8, i8); 8] = [
    (0, -1),
    (-1, 0),
    (1, 0),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];
const fn dir_bit(d: (i8, i8)) -> u8 {
    let mut i = 0;
    while i < 8 {
        if DIRS[i].0 == d.0 && DIRS[i].1 == d.1 {
            return 1 << i;
        }
        i += 1;
    }
    panic!("unknown direction")
}
const fn steps_bits(steps: &[(i8, i8)]) -> u32 {
    let mut b = 0u32;
    let mut i = 0;
    while i < steps.len() {
        b |= 1 << vidx(steps[i].0, steps[i].1);
        i += 1;
    }
    b
}
const fn slides_bits(dirs: &[(i8, i8)]) -> u8 {
    let mut b = 0u8;
    let mut i = 0;
    while i < dirs.len() {
        b |= dir_bit(dirs[i]);
        i += 1;
    }
    b
}
/// Per (promoted, kind): owner-frame steps (5x5 window bits) and slide rays.
const fn kind_moves(promoted: bool, kind: usize) -> (u32, u8) {
    if !promoted {
        match kind {
            0 => (steps_bits(&[(0, -1)]), 0),
            1 => (0, slides_bits(&[(0, -1)])),
            2 => (steps_bits(&[(-1, -2), (1, -2)]), 0),
            3 => (
                steps_bits(&[(-1, -1), (0, -1), (1, -1), (-1, 1), (1, 1)]),
                0,
            ),
            4 => (steps_bits(&GOLD), 0),
            5 => (0, slides_bits(&DIAG)),
            6 => (0, slides_bits(&ORTH)),
            _ => (steps_bits(&KING), 0),
        }
    } else {
        match kind {
            0..=3 => (steps_bits(&GOLD), 0),
            5 => (steps_bits(&ORTH), slides_bits(&DIAG)),
            6 => (steps_bits(&DIAG), slides_bits(&ORTH)),
            _ => (0, 0),
        }
    }
}
/// Movement union of a mask: `MOVES[promoted][mask] = (steps, slides)`.
static MOVES: [[(u32, u8); 256]; 2] = {
    let mut t = [[(0u32, 0u8); 256]; 2];
    let mut p = 0;
    while p < 2 {
        let mut m = 0;
        while m < 256 {
            let mut k = 0;
            while k < 8 {
                if m & (1 << k) != 0 {
                    let (s, r) = kind_moves(p == 1, k);
                    t[p][m].0 |= s;
                    t[p][m].1 |= r;
                }
                k += 1;
            }
            m += 1;
        }
        p += 1;
    }
    t
};
/// Shogitter's `movingBoards`: the kinds that can make a (clipped) vector.
static VEC_KINDS: [[u8; 25]; 2] = {
    let mut t = [[0u8; 25]; 2];
    let unpromoted: [&[(i8, i8)]; 8] = [
        &[(0, -1)],
        &[(0, -1), (0, -2)],
        &[(-1, -2), (1, -2)],
        &[(1, -1), (0, -1), (-1, -1), (1, 1), (-1, 1)],
        &GOLD,
        &[
            (1, -1),
            (-1, -1),
            (1, 1),
            (-1, 1),
            (2, -2),
            (-2, -2),
            (2, 2),
            (-2, 2),
        ],
        &[
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (2, 0),
            (-2, 0),
            (0, 2),
            (0, -2),
        ],
        &KING,
    ];
    let promoted: [&[(i8, i8)]; 8] = [
        &GOLD,
        &GOLD,
        &GOLD,
        &GOLD,
        &[],
        &[
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, -1),
            (-1, -1),
            (1, 1),
            (-1, 1),
            (2, -2),
            (-2, -2),
            (2, 2),
            (-2, 2),
        ],
        &[
            (1, -1),
            (-1, -1),
            (1, 1),
            (-1, 1),
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (2, 0),
            (-2, 0),
            (0, 2),
            (0, -2),
        ],
        &[],
    ];
    let mut k = 0;
    while k < 8 {
        let mut i = 0;
        while i < unpromoted[k].len() {
            let (x, y) = unpromoted[k][i];
            t[0][vidx(x, y)] |= 1 << k;
            i += 1;
        }
        let mut i = 0;
        while i < promoted[k].len() {
            let (x, y) = promoted[k][i];
            t[1][vidx(x, y)] |= 1 << k;
            i += 1;
        }
        k += 1;
    }
    t
};

// ------------------------------------------------------------------ moves

/// A move: a board move (`from` < 81) or a drop of a hand piece identified
/// by its world and mask (identical hand pieces are interchangeable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QMove {
    pub from: Sq,
    pub to: Sq,
    pub promotion: bool,
    pub drop_world: u8,
    pub drop_mask: u8,
}
impl QMove {
    pub fn is_drop(self) -> bool {
        self.from == NONE
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WireHandPiece {
    pub world: u8,
    pub kinds: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WireMove {
    schema_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<[u16; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drop: Option<WireHandPiece>,
    to: [u16; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    promotion: Option<bool>,
}
pub fn kinds_to_names(mask: u8) -> Vec<String> {
    (0..8)
        .filter(|k| mask & (1 << k) != 0)
        .map(|k| KIND_NAMES[k].to_string())
        .collect()
}
pub fn names_to_kinds(names: &[String]) -> Result<u8, String> {
    let mut m = 0;
    for n in names {
        let k = KIND_NAMES
            .iter()
            .position(|k| k == n)
            .ok_or_else(|| format!("unknown kind {n}"))?;
        m |= 1 << k;
    }
    Ok(m)
}
fn wire_sq(at: [u16; 2]) -> Result<Sq, String> {
    let [x, y] = at;
    if !(1..=9).contains(&x) || !(1..=9).contains(&y) {
        return Err(format!("square out of range: {x},{y}"));
    }
    Ok(sq_of(x as u8, y as u8))
}
fn sq_wire(sq: Sq) -> [u16; 2] {
    let (x, y) = xy_of(sq);
    [x as u16, y as u16]
}
impl Serialize for QMove {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let w = if self.is_drop() {
            WireMove {
                schema_version: SCHEMA,
                from: None,
                drop: Some(WireHandPiece {
                    world: self.drop_world,
                    kinds: kinds_to_names(self.drop_mask),
                }),
                to: sq_wire(self.to),
                promotion: None,
            }
        } else {
            WireMove {
                schema_version: SCHEMA,
                from: Some(sq_wire(self.from)),
                drop: None,
                to: sq_wire(self.to),
                promotion: Some(self.promotion),
            }
        };
        w.serialize(s)
    }
}
impl<'de> Deserialize<'de> for QMove {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let w = WireMove::deserialize(d)?;
        let to = wire_sq(w.to).map_err(D::Error::custom)?;
        match (w.from, w.drop) {
            (Some(from), None) => Ok(QMove {
                from: wire_sq(from).map_err(D::Error::custom)?,
                to,
                promotion: w.promotion.unwrap_or(false),
                drop_world: 0,
                drop_mask: 0,
            }),
            (None, Some(h)) if w.promotion != Some(true) => Ok(QMove {
                from: NONE,
                to,
                promotion: false,
                drop_world: h.world,
                drop_mask: names_to_kinds(&h.kinds).map_err(D::Error::custom)?,
            }),
            _ => Err(D::Error::custom("move needs exactly one of from/drop")),
        }
    }
}

// --------------------------------------------------------------- position

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub mask: u8,
    /// Current owner on the board, or holder while in hand.
    pub owner: u8,
    pub promoted: bool,
    /// Board square or `HAND`.
    pub sq: Sq,
}
#[derive(Clone)]
pub struct QPosition {
    pub rule: &'static QRule,
    pub side: u8,
    /// Piece id per square (`NONE` if empty). Piece id = world * 20 + index.
    pub cells: [u8; 81],
    pub pieces: [Piece; 2 * MAX_PIECES],
    pub n: [u8; 2],
    pub winner: Option<u8>,
    pub key: u64,
}
#[inline]
const fn world_of(id: u8) -> usize {
    (id as usize) / MAX_PIECES
}
#[inline]
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WirePiece {
    pub at: [u16; 2],
    pub color: u8,
    pub world: u8,
    pub promoted: bool,
    pub kinds: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WireQPosition {
    pub side_to_move: u8,
    pub pieces: Vec<WirePiece>,
    pub hands: [Vec<WireHandPiece>; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QRequest {
    pub schema_version: u8,
    pub rule_id: u32,
    pub position: WireQPosition,
    /// Inclusive timeline ending at position. Empty means a fresh root.
    #[serde(default)]
    pub history: Vec<WireQPosition>,
}

const KIND_VALUE: [i32; 8] = [90, 300, 330, 500, 560, 800, 950, 0];
const PROMOTED_VALUE: [i32; 8] = [520, 500, 500, 540, 0, 1000, 1200, 0];

impl QPosition {
    pub fn start(rule: &'static QRule) -> Self {
        let mut p = Self::empty(rule, rule.first);
        for color in 0..2u8 {
            for y in 1..=9u8 {
                for x in 1..=9u8 {
                    let Some(kind) = start_kind(color, x, y) else {
                        continue;
                    };
                    if color == 1 && rule.holes.contains(&(x, y)) {
                        continue;
                    }
                    let mask = if rule.pawn_fixed && kind == 0 {
                        FU
                    } else {
                        rule.all[color as usize]
                    };
                    p.add(
                        color as usize,
                        Piece {
                            mask,
                            owner: color,
                            promoted: false,
                            sq: sq_of(x, y),
                        },
                    );
                }
            }
        }
        for w in 0..2 {
            assert!(p.propagate(w));
        }
        p.rehash();
        p
    }
    fn empty(rule: &'static QRule, side: u8) -> Self {
        Self {
            rule,
            side,
            cells: [NONE; 81],
            pieces: [Piece {
                mask: 0,
                owner: 0,
                promoted: false,
                sq: HAND,
            }; 2 * MAX_PIECES],
            n: [0; 2],
            winner: None,
            key: 0,
        }
    }
    fn add(&mut self, world: usize, piece: Piece) -> u8 {
        let id = (world * MAX_PIECES + self.n[world] as usize) as u8;
        self.n[world] += 1;
        self.pieces[id as usize] = piece;
        if piece.sq != HAND {
            self.cells[piece.sq as usize] = id;
        }
        id
    }
    #[inline]
    pub fn world_ids(&self, w: usize) -> core::ops::Range<usize> {
        w * MAX_PIECES..w * MAX_PIECES + self.n[w] as usize
    }
    fn propagate(&mut self, w: usize) -> bool {
        let mut masks = [0u8; MAX_PIECES];
        let r = self.world_ids(w);
        let n = r.len();
        for (i, id) in r.clone().enumerate() {
            masks[i] = self.pieces[id].mask;
        }
        if !propagate(&mut masks[..n], &self.rule.caps[w]) {
            return false;
        }
        for (i, id) in r.enumerate() {
            self.pieces[id].mask = masks[i];
        }
        true
    }
    fn rehash(&mut self) {
        let mut h: u64 = if self.side == 1 {
            0x5bd1e9955bd1e995
        } else {
            0
        };
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            let w = world_of(id as u8) as u64;
            if p.sq == HAND {
                h = h.wrapping_add(mix(0x1_0000_0000
                    | (u64::from(p.owner) << 16)
                    | (w << 8)
                    | u64::from(p.mask)));
            } else {
                h ^= mix((u64::from(p.sq) << 24)
                    | (u64::from(p.owner) << 18)
                    | (u64::from(p.promoted) << 17)
                    | (w << 16)
                    | u64::from(p.mask));
            }
        }
        self.key = h;
    }

    pub fn from_wire(rule: &'static QRule, w: &WireQPosition) -> Result<Self, String> {
        if w.side_to_move > 1 {
            return Err("sideToMove must be 0 or 1".into());
        }
        let mut p = Self::empty(rule, w.side_to_move);
        for wp in &w.pieces {
            let sq = wire_sq(wp.at)?;
            if wp.color > 1 || wp.world > 1 {
                return Err("color and world must be 0 or 1".into());
            }
            if p.cells[sq as usize] != NONE {
                return Err("two pieces on one square".into());
            }
            if p.n[wp.world as usize] as usize == MAX_PIECES {
                return Err("too many pieces in a world".into());
            }
            let mask = names_to_kinds(&wp.kinds)?;
            if wp.promoted && mask & (KI | OU) != 0 {
                return Err("a promoted piece cannot be gold or king".into());
            }
            p.add(
                wp.world as usize,
                Piece {
                    mask,
                    owner: wp.color,
                    promoted: wp.promoted,
                    sq,
                },
            );
        }
        for (holder, hand) in w.hands.iter().enumerate() {
            for h in hand {
                if h.world > 1 {
                    return Err("world must be 0 or 1".into());
                }
                if p.n[h.world as usize] as usize == MAX_PIECES {
                    return Err("too many pieces in a world".into());
                }
                let mask = names_to_kinds(&h.kinds)?;
                p.add(
                    h.world as usize,
                    Piece {
                        mask,
                        owner: holder as u8,
                        promoted: false,
                        sq: HAND,
                    },
                );
            }
        }
        for world in 0..2 {
            let total: u8 = rule.counts[world].iter().sum();
            if p.n[world] != total {
                return Err(format!(
                    "world {world} has {} pieces, rule {} needs {total}",
                    p.n[world], rule.id
                ));
            }
            if !p.propagate(world) {
                return Err("inconsistent superpositions".into());
            }
        }
        // A determined king in hand means the game already ended.
        for id in p.world_ids(0).chain(p.world_ids(1)) {
            let q = p.pieces[id];
            if q.sq == HAND && q.mask == OU {
                p.winner = Some(q.owner);
            }
        }
        p.rehash();
        Ok(p)
    }
    pub fn to_wire(&self) -> WireQPosition {
        let mut pieces = vec![];
        let mut hands: [Vec<WireHandPiece>; 2] = [vec![], vec![]];
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            let world = world_of(id as u8) as u8;
            if p.sq == HAND {
                hands[p.owner as usize].push(WireHandPiece {
                    world,
                    kinds: kinds_to_names(p.mask),
                });
            } else {
                pieces.push(WirePiece {
                    at: sq_wire(p.sq),
                    color: p.owner,
                    world,
                    promoted: p.promoted,
                    kinds: kinds_to_names(p.mask),
                });
            }
        }
        pieces.sort();
        for h in &mut hands {
            h.sort();
        }
        WireQPosition {
            side_to_move: self.side,
            pieces,
            hands,
        }
    }

    /// Board destinations of piece `id` (own-occupied squares excluded).
    #[inline]
    fn for_each_destination(&self, id: usize, mut f: impl FnMut(Sq)) {
        let p = self.pieces[id];
        let (steps, slides) = MOVES[p.promoted as usize][p.mask as usize];
        let (x, y) = xy_of(p.sq);
        let (x, y) = (x as i8, y as i8);
        let flip: i8 = if p.owner == 0 { 1 } else { -1 };
        let mut seen: u128 = 0;
        let mut emit = |sq: Sq, seen: &mut u128| {
            if *seen & (1 << sq) == 0 {
                *seen |= 1 << sq;
                f(sq);
            }
        };
        let mut s = steps;
        while s != 0 {
            let b = s.trailing_zeros() as i8;
            s &= s - 1;
            let (dx, dy) = ((b % 5 - 2) * flip, (b / 5 - 2) * flip);
            let (tx, ty) = (x + dx, y + dy);
            if (1..=9).contains(&tx) && (1..=9).contains(&ty) {
                let t = sq_of(tx as u8, ty as u8);
                let c = self.cells[t as usize];
                if c == NONE || self.pieces[c as usize].owner != p.owner {
                    emit(t, &mut seen);
                }
            }
        }
        let mut r = slides;
        while r != 0 {
            let i = r.trailing_zeros() as usize;
            r &= r - 1;
            let (dx, dy) = (DIRS[i].0 * flip, DIRS[i].1 * flip);
            let (mut tx, mut ty) = (x + dx, y + dy);
            while (1..=9).contains(&tx) && (1..=9).contains(&ty) {
                let t = sq_of(tx as u8, ty as u8);
                let c = self.cells[t as usize];
                if c == NONE {
                    emit(t, &mut seen);
                } else {
                    if self.pieces[c as usize].owner != p.owner {
                        emit(t, &mut seen);
                    }
                    break;
                }
                tx += dx;
                ty += dy;
            }
        }
    }
    /// Mask a board move leaves on the mover (0 if the move is illegal).
    #[inline]
    fn moved_mask(&self, p: Piece, to: Sq, promotion: bool) -> u8 {
        let (fx, fy) = xy_of(p.sq);
        let (tx, ty) = xy_of(to);
        let flip: i8 = if p.owner == 0 { 1 } else { -1 };
        let dx = ((tx as i8 - fx as i8) * flip).clamp(-2, 2);
        let dy = ((ty as i8 - fy as i8) * flip).clamp(-2, 2);
        let base = VEC_KINDS[p.promoted as usize][vidx(dx, dy)] & p.mask;
        if p.promoted {
            return if promotion { 0 } else { base };
        }
        if promotion {
            let zone = dan(to, p.owner) <= 3 || dan(p.sq, p.owner) <= 3;
            if !zone || p.mask & !(KI | OU) == 0 {
                return 0;
            }
            base & !(KI | OU)
        } else {
            base & !match dan(to, p.owner) {
                1 => FU | KY | KE,
                2 => KE,
                _ => 0,
            }
        }
    }
    fn drop_mask(mask: u8, to: Sq, holder: u8) -> u8 {
        mask & !match dan(to, holder) {
            1 => FU | KY | KE,
            2 => KE,
            _ => 0,
        }
    }
    pub fn moves(&self) -> Vec<QMove> {
        let mut out = Vec::with_capacity(256);
        if self.winner.is_some() {
            return out;
        }
        self.moves_into(&mut out);
        out
    }
    pub fn moves_into(&self, out: &mut Vec<QMove>) {
        let side = self.side;
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            if p.owner != side || p.sq == HAND {
                continue;
            }
            self.for_each_destination(id, |to| {
                for promotion in [false, true] {
                    if self.moved_mask(p, to, promotion) != 0 {
                        out.push(QMove {
                            from: p.sq,
                            to,
                            promotion,
                            drop_world: 0,
                            drop_mask: 0,
                        });
                    }
                }
            });
        }
        // Drops: one per distinct (world, mask) in hand.
        let mut kinds: [(u8, u8); 2 * MAX_PIECES] = [(0, 0); 2 * MAX_PIECES];
        let mut nk = 0;
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            if p.sq != HAND || p.owner != side {
                continue;
            }
            let key = (world_of(id as u8) as u8, p.mask);
            if !kinds[..nk].contains(&key) {
                kinds[nk] = key;
                nk += 1;
            }
        }
        if nk == 0 {
            return;
        }
        // Files holding an own, unpromoted piece determined to be a pawn.
        let mut fu_files = 0u16;
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            if p.sq != HAND && p.owner == side && !p.promoted && p.mask == FU {
                fu_files |= 1 << xy_of(p.sq).0;
            }
        }
        for &(world, mask) in &kinds[..nk] {
            for to in 0..81u8 {
                if self.cells[to as usize] != NONE {
                    continue;
                }
                if Self::drop_mask(mask, to, side) == 0 {
                    continue;
                }
                if mask == FU && fu_files & (1 << xy_of(to).0) != 0 {
                    continue;
                }
                out.push(QMove {
                    from: NONE,
                    to,
                    promotion: false,
                    drop_world: world,
                    drop_mask: mask,
                });
            }
        }
    }
    /// Board captures only (quiescence candidates): steps onto opponent
    /// pieces and the first blocker of each ray.
    pub fn captures_into(&self, out: &mut Vec<QMove>) {
        let side = self.side;
        let flip: i8 = if side == 0 { 1 } else { -1 };
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            if p.owner != side || p.sq == HAND {
                continue;
            }
            let (steps, slides) = MOVES[p.promoted as usize][p.mask as usize];
            let (x, y) = xy_of(p.sq);
            let (x, y) = (x as i8, y as i8);
            let mut seen: u128 = 0;
            let mut emit = |to: Sq, out: &mut Vec<QMove>| {
                if seen & (1 << to) != 0 {
                    return;
                }
                seen |= 1 << to;
                for promotion in [false, true] {
                    if self.moved_mask(p, to, promotion) != 0 {
                        out.push(QMove {
                            from: p.sq,
                            to,
                            promotion,
                            drop_world: 0,
                            drop_mask: 0,
                        });
                    }
                }
            };
            let mut st = steps;
            while st != 0 {
                let b = st.trailing_zeros() as i8;
                st &= st - 1;
                let (tx, ty) = (x + (b % 5 - 2) * flip, y + (b / 5 - 2) * flip);
                if (1..=9).contains(&tx) && (1..=9).contains(&ty) {
                    let t = sq_of(tx as u8, ty as u8);
                    let c = self.cells[t as usize];
                    if c != NONE && self.pieces[c as usize].owner != side {
                        emit(t, out);
                    }
                }
            }
            let mut r = slides;
            while r != 0 {
                let i = r.trailing_zeros() as usize;
                r &= r - 1;
                let (dx, dy) = (DIRS[i].0 * flip, DIRS[i].1 * flip);
                let (mut tx, mut ty) = (x + dx, y + dy);
                while (1..=9).contains(&tx) && (1..=9).contains(&ty) {
                    let t = sq_of(tx as u8, ty as u8);
                    let c = self.cells[t as usize];
                    if c != NONE {
                        if self.pieces[c as usize].owner != side {
                            emit(t, out);
                        }
                        break;
                    }
                    tx += dx;
                    ty += dy;
                }
            }
        }
    }
    pub fn is_legal(&self, mv: QMove) -> bool {
        self.winner.is_none() && self.moves().contains(&mv)
    }
    /// Plays a move generated by `moves` (no legality check).
    pub fn play_unchecked(&self, mv: QMove) -> Self {
        let mut n = self.clone();
        n.apply(mv);
        n
    }
    pub fn apply(&mut self, mv: QMove) {
        let side = self.side;
        if mv.is_drop() {
            let id = self
                .world_ids(mv.drop_world as usize)
                .find(|&id| {
                    let p = self.pieces[id];
                    p.sq == HAND && p.owner == side && p.mask == mv.drop_mask
                })
                .expect("drop piece in hand");
            let nm = Self::drop_mask(mv.drop_mask, mv.to, side);
            let p = &mut self.pieces[id];
            p.sq = mv.to;
            self.cells[mv.to as usize] = id as u8;
            if nm != p.mask {
                p.mask = nm;
                let ok = self.propagate(mv.drop_world as usize);
                debug_assert!(ok);
            }
        } else {
            let id = self.cells[mv.from as usize] as usize;
            let p = self.pieces[id];
            let nm = self.moved_mask(p, mv.to, mv.promotion);
            debug_assert!(nm != 0);
            let captured = self.cells[mv.to as usize];
            self.cells[mv.from as usize] = NONE;
            self.cells[mv.to as usize] = id as u8;
            {
                let q = &mut self.pieces[id];
                q.sq = mv.to;
                q.promoted |= mv.promotion;
            }
            if nm != p.mask {
                self.pieces[id].mask = nm;
                let ok = self.propagate(world_of(id as u8));
                debug_assert!(ok);
            }
            if captured != NONE {
                let c = captured as usize;
                let q = &mut self.pieces[c];
                q.sq = HAND;
                q.owner = side;
                q.promoted = false;
                if q.mask == OU {
                    // Only the king could be here: capturing it ends the game.
                    self.winner = Some(side);
                } else if q.mask & OU != 0 {
                    q.mask &= !OU;
                    let ok = self.propagate(world_of(captured));
                    debug_assert!(ok);
                }
            }
        }
        self.side ^= 1;
        self.rehash();
    }

    // ------------------------------------------------------------ evaluation

    #[inline]
    fn piece_value(p: Piece) -> i32 {
        let table = if p.promoted {
            &PROMOTED_VALUE
        } else {
            &KIND_VALUE
        };
        let m = p.mask & !OU;
        if m == 0 {
            return 0;
        }
        let (mut sum, mut cnt) = (0, 0);
        for (k, v) in table.iter().enumerate() {
            if m & (1 << k) != 0 {
                sum += v;
                cnt += 1;
            }
        }
        sum / cnt
    }
    /// Value of the piece a move captures (0 if none); a determined king
    /// is worth the game.
    pub fn capture_value(&self, mv: QMove) -> i32 {
        if mv.is_drop() {
            return 0;
        }
        let c = self.cells[mv.to as usize];
        if c == NONE {
            return 0;
        }
        let q = self.pieces[c as usize];
        if q.mask == OU {
            return 100_000;
        }
        Self::piece_value(q) + if q.mask & OU != 0 { 150 } else { 0 }
    }
    /// Pieces of `color`'s world that might still be its king, on the board.
    pub fn king_candidates(&self, color: u8) -> u32 {
        self.world_ids(color as usize)
            .filter(|&id| {
                let p = self.pieces[id];
                p.sq != HAND && p.mask & OU != 0
            })
            .count() as u32
    }
    /// Approximate marginals P(piece is kind) of world `w` under a uniform
    /// distribution over consistent assignments: Sinkhorn balancing of the
    /// mask matrix to row sums 1 and column sums = initial counts. Unlike
    /// 1/|mask| averages, a world's expected material is then conserved when
    /// pieces collapse, so collapsing into a rook is not a material gain.
    pub fn marginals(&self, w: usize) -> [[f32; 8]; MAX_PIECES] {
        // Pieces with equal masks share marginals: balance distinct masks
        // weighted by multiplicity, then copy back.
        let mut masks = [0u8; MAX_PIECES];
        let mut mult = [0f32; MAX_PIECES];
        let mut group = [0usize; MAX_PIECES];
        let mut g = 0;
        for (i, id) in self.world_ids(w).enumerate() {
            let mask = self.pieces[id].mask;
            let j = match masks[..g].iter().position(|&m| m == mask) {
                Some(j) => j,
                None => {
                    masks[g] = mask;
                    g += 1;
                    g - 1
                }
            };
            mult[j] += 1.;
            group[i] = j;
        }
        let mut p = [[0f32; 8]; MAX_PIECES];
        for (row, &mask) in p.iter_mut().zip(&masks[..g]) {
            let c = mask.count_ones() as f32;
            for (k, v) in row.iter_mut().enumerate() {
                if mask & (1 << k) != 0 {
                    *v = 1. / c;
                }
            }
        }
        if g > 1 {
            let counts = self.rule.counts[w];
            for _ in 0..8 {
                for k in 0..8 {
                    let col: f32 = (0..g).map(|j| mult[j] * p[j][k]).sum();
                    if col > 0. {
                        let f = f32::from(counts[k]) / col;
                        (0..g).for_each(|j| p[j][k] *= f);
                    }
                }
                for r in p[..g].iter_mut() {
                    let row: f32 = r.iter().sum();
                    if row > 0. {
                        let inv = 1. / row;
                        r.iter_mut().for_each(|v| *v *= inv);
                    }
                }
            }
        }
        let mut m = [[0f32; 8]; MAX_PIECES];
        for i in 0..self.n[w] as usize {
            m[i] = p[group[i]];
        }
        m
    }
    /// Handcrafted evaluation from the side to move's perspective:
    /// expected material (Sinkhorn marginals), hand bonus, a small bonus for
    /// unresolved pieces and a penalty for few king candidates.
    pub fn evaluate(&self) -> i32 {
        const CANDIDATE_PENALTY: [i32; 9] = [0, 400, 160, 70, 30, 10, 0, 0, 0];
        let mut score = [0f32; 2];
        for w in 0..2 {
            let marg = self.marginals(w);
            for (i, id) in self.world_ids(w).enumerate() {
                let p = self.pieces[id];
                let table = if p.promoted {
                    &PROMOTED_VALUE
                } else {
                    &KIND_VALUE
                };
                let v: f32 = (0..8).map(|k| marg[i][k] * table[k] as f32).sum();
                if p.sq == HAND {
                    score[p.owner as usize] += v * 1.1;
                } else {
                    score[p.owner as usize] += v + 6. * (p.mask.count_ones() as f32 - 1.);
                }
            }
        }
        let mut score = [score[0] as i32, score[1] as i32];
        for (c, sc) in score.iter_mut().enumerate() {
            let k = self.king_candidates(c as u8).min(8) as usize;
            *sc -= CANDIDATE_PENALTY[k];
        }
        let s = self.side as usize;
        (score[s] - score[s ^ 1]).clamp(-MATE + 1000, MATE - 1000)
    }
    /// Whether board piece `id` attacks `target` (geometry + blockers only).
    #[inline]
    pub fn attacks_square(&self, id: usize, target: Sq) -> bool {
        let p = self.pieces[id];
        let (steps, slides) = MOVES[p.promoted as usize][p.mask as usize];
        let (fx, fy) = xy_of(p.sq);
        let (tx, ty) = xy_of(target);
        let flip: i8 = if p.owner == 0 { 1 } else { -1 };
        let dx = (tx as i8 - fx as i8) * flip;
        let dy = (ty as i8 - fy as i8) * flip;
        if (dx, dy) == (0, 0) {
            return false;
        }
        if dx.abs() <= 2 && dy.abs() <= 2 && steps & (1 << vidx(dx, dy)) != 0 {
            return true;
        }
        if slides == 0 || !(dx == 0 || dy == 0 || dx.abs() == dy.abs()) {
            return false;
        }
        let unit = (dx.signum(), dy.signum());
        if slides & dir_bit(unit) == 0 {
            return false;
        }
        // Walk the board frame between the squares; all must be empty.
        let (ux, uy) = (unit.0 * flip, unit.1 * flip);
        let (mut x, mut y) = (fx as i8 + ux, fy as i8 + uy);
        while (x, y) != (tx as i8, ty as i8) {
            if self.cells[sq_of(x as u8, y as u8) as usize] != NONE {
                return false;
            }
            x += ux;
            y += uy;
        }
        true
    }
    /// Whether any board piece owned by `color` attacks `target`.
    pub fn square_attacked_by(&self, target: Sq, color: u8) -> bool {
        for id in self.world_ids(0).chain(self.world_ids(1)) {
            let p = self.pieces[id];
            if p.sq != HAND && p.owner == color && self.attacks_square(id, target) {
                return true;
            }
        }
        false
    }
    /// Whether `color`'s determined king can be captured right now.
    pub fn king_attacked(&self, color: u8) -> bool {
        match self
            .world_ids(color as usize)
            .find(|&id| self.pieces[id].mask == OU && self.pieces[id].sq != HAND)
        {
            Some(king) => self.square_attacked_by(self.pieces[king].sq, color ^ 1),
            None => false,
        }
    }
}

// ------------------------------------------------------------------- game

#[derive(Clone)]
pub struct QGame {
    pub history: Vec<QPosition>,
}
impl QGame {
    pub fn new(rule: &'static QRule) -> Self {
        Self {
            history: vec![QPosition::start(rule)],
        }
    }
    pub fn parse(json: &str) -> Result<Self, String> {
        let req: QRequest = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if req.schema_version != SCHEMA {
            return Err("unsupported schemaVersion".into());
        }
        let rule = rule_by_id(req.rule_id).ok_or("unsupported ruleId")?;
        let current = QPosition::from_wire(rule, &req.position)?;
        let mut game = Self { history: vec![] };
        for wire in &req.history {
            let next = QPosition::from_wire(rule, wire)?;
            if let Some(prev) = game.history.last() {
                if game.outcome() != Outcome::ONGOING {
                    return Err("history continues after game end".into());
                }
                if !prev
                    .moves()
                    .into_iter()
                    .any(|mv| prev.play_unchecked(mv).to_wire() == *wire)
                {
                    return Err("illegal history transition".into());
                }
            }
            game.history.push(next);
        }
        if game.history.is_empty() {
            game.history.push(current);
        } else if game.current().to_wire() != req.position {
            return Err("history must end at position".into());
        }
        Ok(game)
    }
    pub fn current(&self) -> &QPosition {
        self.history.last().unwrap()
    }
    pub fn position_hash(&self) -> u64 {
        self.current().key
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(&QRequest {
            schema_version: SCHEMA,
            rule_id: self.current().rule.id,
            position: self.current().to_wire(),
            history: self.history.iter().map(QPosition::to_wire).collect(),
        })
        .unwrap()
    }
    pub fn outcome(&self) -> Outcome {
        let current = self.current();
        if let Some(w) = current.winner {
            return Outcome::win(w);
        }
        // Fourfold repetition (same side to move) is a draw, unless one side
        // attacked the other's determined king at every one of its turns
        // since the first occurrence: that perpetual checker loses.
        let matches: Vec<usize> = (0..self.history.len())
            .filter(|&i| self.history[i].key == current.key)
            .collect();
        if matches.len() < 4 {
            return Outcome::ONGOING;
        }
        let first = matches[0];
        for victim in [current.side, current.side ^ 1] {
            if self.history[first + 1..]
                .iter()
                .filter(|p| p.side == victim)
                .all(|p| p.king_attacked(victim))
            {
                return Outcome::win(victim);
            }
        }
        Outcome::DRAW
    }
    pub fn moves(&self) -> Vec<QMove> {
        if self.outcome() == Outcome::ONGOING {
            self.current().moves()
        } else {
            vec![]
        }
    }
    pub fn play(&mut self, mv: QMove) -> Result<(), String> {
        if !self.moves().contains(&mv) {
            return Err("illegal move".into());
        }
        self.push(mv);
        Ok(())
    }
    pub fn push(&mut self, mv: QMove) {
        let next = self.current().play_unchecked(mv);
        self.history.push(next);
    }
    pub fn perft(&mut self, depth: u8) -> u64 {
        if depth == 0 {
            return 1;
        }
        let moves = self.moves();
        if depth == 1 {
            return moves.len() as u64;
        }
        let mut n = 0;
        for mv in moves {
            self.push(mv);
            n += self.perft(depth - 1);
            self.history.pop();
        }
        n
    }
}
impl SearchGame for QGame {
    type Move = QMove;
    const SCHEMA: u8 = SCHEMA;
    const REDUCE_QUIET_MOVES: bool = true;
    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<QMove>> {
        if stop() {
            return None;
        }
        let mut moves = QGame::moves(self);
        moves.truncate(limit);
        Some(moves)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        if stop() {
            None
        } else {
            Some(QGame::outcome(self))
        }
    }
    fn side(&self) -> u8 {
        self.current().side
    }
    fn evaluate(&self) -> i32 {
        self.current().evaluate()
    }
    fn push(&mut self, mv: QMove) {
        QGame::push(self, mv);
    }
    fn pop(&mut self) {
        self.history.pop();
    }
    fn key(&self) -> u64 {
        self.current().key
    }
    fn capture_value(&self, mv: QMove) -> i32 {
        self.current().capture_value(mv)
    }
    fn promotion(mv: QMove) -> bool {
        mv.promotion
    }
    fn quiet_for_reduction(&self, mv: QMove) -> bool {
        !mv.promotion && self.current().capture_value(mv) == 0
    }
    fn royal_threatened(&self, side: u8) -> bool {
        self.current().king_attacked(side)
    }
}

// --------------------------------------------------------------- JSON API

pub fn start_position_json_for(rule_id: u32) -> Result<String, String> {
    let rule = rule_by_id(rule_id).ok_or("unsupported ruleId")?;
    Ok(QGame::new(rule).to_json())
}
pub fn start_position_json() -> String {
    start_position_json_for(RULE_ID).unwrap()
}
pub fn validate_position_json(json: &str) -> Result<String, String> {
    Ok(QGame::parse(json)?.to_json())
}
pub fn legal_moves_json(json: &str) -> Result<String, String> {
    serde_json::to_string(&QGame::parse(json)?.moves()).map_err(|e| e.to_string())
}
pub fn apply_move_json(json: &str, mv: &str) -> Result<String, String> {
    let mut game = QGame::parse(json)?;
    let mv = serde_json::from_str(mv).map_err(|e| e.to_string())?;
    game.play(mv)?;
    Ok(game.to_json())
}
pub fn inspect_json(json: &str) -> Result<String, String> {
    let g = QGame::parse(json)?;
    Ok(serde_json::json!({
        "schemaVersion": SCHEMA,
        "positionHash": format!("{:016x}", g.position_hash()),
        "outcome": g.outcome(),
        "evaluation": g.current().evaluate(),
        "kingCandidates": [g.current().king_candidates(0), g.current().king_candidates(1)],
    })
    .to_string())
}
pub fn perft_json(json: &str, depth: u8) -> Result<String, String> {
    if depth > 5 {
        return Err("quantum perft depth must be <= 5".into());
    }
    let mut g = QGame::parse(json)?;
    let start = Instant::now();
    let nodes = g.perft(depth);
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    Ok(serde_json::json!({"nodes":nodes,"elapsedMs":elapsed,"nps":(nodes as f64*1000./elapsed.max(0.001)) as u64}).to_string())
}
pub fn search_position(
    game: &mut QGame,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<super::SearchResult<QMove>, String> {
    search::search(game, max_depth, timeout_ms, node_budget, None)
}
/// Search with a native caller's stop flag.
pub fn search_position_cancellable(
    game: &QGame,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    stop: &core::sync::atomic::AtomicBool,
) -> Result<super::SearchResult<QMove>, String> {
    search::search(game, max_depth, timeout_ms, node_budget, Some(stop))
}
pub fn search_json(
    json: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<String, String> {
    let mut game = QGame::parse(json)?;
    search_position(&mut game, max_depth, timeout_ms, node_budget)?.to_json()
}
/// Search with a learned evaluation.
pub fn search_json_with_nnue(
    json: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    net: &QNnue,
) -> Result<String, String> {
    let game = QGame::parse(json)?;
    search::Searcher::new(timeout_ms, node_budget, None)
        .with_nnue(Some(net))
        .run(&game, max_depth, timeout_ms, node_budget, None)?
        .to_json()
}

pub mod nnue;
pub use nnue::QNnue;
pub mod search;
#[cfg(test)]
mod tests;
