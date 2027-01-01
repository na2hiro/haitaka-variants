//! Piece-ID features and search entry points for the small net of the JSON
//! engines (the classical v3 rules and the large v4 rules).
use super::*;
use crate::extended::search::SearchResult;

#[cfg(feature = "minishogi-3d")]
mod king_zones;
#[cfg(feature = "minishogi-3d")]
use king_zones::{KingView, KingZones};

const LARGE: bool = cfg!(any(
    feature = "tenjiku-dai",
    feature = "dai-dai",
    feature = "maka-dai-dai",
    feature = "taishogi",
    feature = "taikyoku"
));
/// Transformer width (L1). The large rules have 33,792 to 60,040 features, so
/// half the width keeps their nets near the size of the Dai Shogi net.
pub const WIDTH: usize = if LARGE { 128 } else { 256 };
pub const BUCKETS: usize = 8;
/// Feature slots per side in a training row. The rules listed here start with
/// that many pieces; every other rule fits in 96, so their rows keep that width.
pub const ROW_CAPACITY: usize = if cfg!(feature = "daishogi") {
    130
} else if cfg!(feature = "tenjiku-dai") {
    156
} else if cfg!(any(feature = "dai-dai", feature = "maka-dai-dai")) {
    192
} else if cfg!(feature = "taishogi") {
    354
} else if cfg!(feature = "taikyoku") {
    804
} else {
    96
};

/// How many features a rule can have on at once.
pub struct FeatureCounts {
    /// Copies of the piece inventory in play, for the reserve features.
    multiplier: usize,
    max_pieces: usize,
    max_active: usize,
}

/// What the feature layout needs to know about a rule.
pub trait FeatureRule: CaptureRoyalRule + Clone + 'static {
    const ROW_CAPACITY: usize = ROW_CAPACITY;
    /// The piece whose reserve is a number instead of a set of pieces.
    const STONE: Option<PieceId> = None;
    /// Self-play stops once a side keeps this lead.
    const ADJUDICATE_SCORE: i32 = 3000;
    /// A side whose search finds no move has lost.
    const STUCK_LOSES: bool = false;
    fn counts() -> FeatureCounts;
    /// Leading `PIECES` entries with board features of their own.
    const FEATURE_KINDS: usize = Self::PIECES.len();
    /// The entry whose board features a piece uses, below `FEATURE_KINDS`.
    /// Entries that play alike can share one.
    #[inline]
    fn feature_kind(id: PieceId) -> usize {
        usize::from(id.0)
    }
    /// The entry whose name and value stand for a kind of feature.
    #[inline]
    fn feature_piece(kind: usize) -> usize {
        kind
    }
    /// Board features per piece and side.
    const FEATURE_SQUARES: usize = Self::Geometry::SQUARES;
    /// The feature of a square, as its player sees it, below `FEATURE_SQUARES`.
    #[inline]
    fn feature_square(square: usize) -> usize {
        square
    }
    /// The piece has reserve features of its own.
    fn in_reserve(_id: PieceId) -> bool {
        false
    }
    /// Append the features of the rule's own state (whose turn phase, castling, ...).
    fn state_features(
        _material: &mut Vec<i32>,
        _hand_offsets: &[usize],
        _hash_bytes: &mut dyn FnMut(&[u8]),
    ) {
    }
    fn state_rows<'a>(
        _layout: &'a FeatureLayout<Self>,
        _position: &'a Position<Self>,
        _perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        std::iter::empty()
    }
    fn bucket(pieces: usize, max_pieces: usize) -> usize {
        ((pieces.saturating_sub(1) * BUCKETS) / max_pieces).min(BUCKETS - 1)
    }
}

/// Files of Tai Shogi that share a feature: every rank keeps its own, and the
/// 25 files form nine zones, with the central file alone. 132 pieces on 625
/// squares would need 165,000 features, past the u16 rows and 40 MB.
#[cfg(feature = "taishogi")]
const fn file_zone(file: usize) -> usize {
    if file < 12 {
        file / 3
    } else if file == 12 {
        4
    } else {
        5 + (file - 13) / 3
    }
}

/// Squares of Taikyoku Shogi that share a feature: the 36 files form five zones
/// by their distance from the edge (left and right alike), and the 36 ranks
/// nineteen zones of two ranks. The ranks next to the promotion zones (0 to 10
/// and 25 to 35) stand alone, so no zone crosses the border. 316 kinds of pieces
/// leave room for 103 zones within the u16 rows.
#[cfg(feature = "taikyoku")]
const fn taikyoku_zone(file: usize, rank: usize) -> usize {
    let edge = if file < 18 { file } else { 35 - file };
    let file_zone = if edge < 12 {
        edge / 4
    } else {
        3 + (edge - 12) / 3
    };
    let rank_zone = if rank < 11 {
        rank / 2
    } else if rank < 25 {
        6 + (rank - 11) / 2
    } else {
        13 + (rank - 24) / 2
    };
    file_zone * 19 + rank_zone
}

#[cfg(any(
    feature = "tenjiku-dai",
    feature = "dai-dai",
    feature = "maka-dai-dai",
    feature = "taishogi",
    feature = "taikyoku"
))]
impl FeatureRule for crate::extended::large::LargeRule {
    // Entries that differ only in their promotion origin (22 of the 98 in Maka
    // Dai Dai Shogi) share features, which keeps the indices within u16.
    const FEATURE_KINDS: usize = crate::extended::large::FEATURE_KINDS;
    #[inline]
    fn feature_kind(id: PieceId) -> usize {
        usize::from(crate::extended::large::FEATURE_KIND[usize::from(id.0)])
    }
    #[inline]
    fn feature_piece(kind: usize) -> usize {
        usize::from(crate::extended::large::FEATURE_PIECES[kind])
    }
    #[cfg(feature = "taikyoku")]
    const FEATURE_SQUARES: usize = 5 * 19;
    #[cfg(feature = "taikyoku")]
    #[inline]
    fn feature_square(square: usize) -> usize {
        taikyoku_zone(square / 36, square % 36)
    }
    #[cfg(feature = "taishogi")]
    const FEATURE_SQUARES: usize = 9 * 25;
    #[cfg(feature = "taishogi")]
    #[inline]
    fn feature_square(square: usize) -> usize {
        file_zone(square / 25) * 25 + square % 25
    }
    fn counts() -> FeatureCounts {
        let max_pieces = Self::INVENTORY.iter().sum::<usize>() * 2;
        FeatureCounts {
            multiplier: 2,
            max_pieces,
            max_active: max_pieces,
        }
    }
}

pub const fn row_capacity<R: FeatureRule>() -> usize {
    R::ROW_CAPACITY
}

const fn classical_row_capacity<R: ClassicalRule>() -> usize {
    if R::NUMBERS.is_some() {
        // Ten pieces: small rows keep the training data eight times smaller.
        return 10;
    }
    if R::GO_HYBRID {
        return 104;
    }
    if R::LOCAL_RANKS != R::Geometry::HEIGHT {
        let mut inventory = 0;
        let mut i = 0;
        while i < R::INVENTORY.len() {
            inventory += R::INVENTORY[i];
            i += 1;
        }
        let capacity = inventory * R::INVENTORY_MULTIPLIER;
        if capacity > ROW_CAPACITY {
            return capacity;
        }
    }
    ROW_CAPACITY
}

impl<R: ClassicalRule> FeatureRule for R {
    const ROW_CAPACITY: usize = classical_row_capacity::<R>();
    const STONE: Option<PieceId> = R::UNLIMITED_RESERVE;
    const ADJUDICATE_SCORE: i32 = if R::GO_HYBRID { 12_000 } else { 3000 };
    const STUCK_LOSES: bool = R::STUCK_LOSES;

    fn counts() -> FeatureCounts {
        // Existing no-hand networks use twice the inventory sum in their
        // serialized layout. Hasami counts both armies in its inventory.
        let multiplier = if R::Hands::ENABLED || R::HASAMI || R::NUMBERS.is_some() {
            R::INVENTORY_MULTIPLIER
        } else {
            2
        };
        let inventory = R::INVENTORY.iter().sum::<usize>() * multiplier;
        let max_pieces = if R::GO_HYBRID {
            R::Geometry::SQUARES
        } else {
            inventory
        };
        let max_state_rows = if R::DISTINCT_MOVERS {
            3
        } else {
            usize::from(!R::TURN_SCHEDULE.is_empty())
        };
        let max_state_rows = max_state_rows
            + 2 * usize::from(R::ALL_IN || R::RANDOM_DESTINATION)
            + match R::SPECIAL {
                Special::Alice => max_pieces,
                Special::Tokoyo => max_pieces + 3,
                Special::Speed | Special::Duck => 1,
                _ => 0,
            };
        let max_active = if R::GO_HYBRID {
            R::Geometry::SQUARES + inventory + 2
        } else if R::CHESS_HYBRID {
            inventory + 8 + 2 + 1
        } else {
            max_pieces + max_state_rows
        };
        FeatureCounts {
            multiplier,
            max_pieces,
            max_active,
        }
    }

    fn in_reserve(id: PieceId) -> bool {
        R::Hands::ENABLED && R::droppable(id)
    }

    fn state_features(
        material: &mut Vec<i32>,
        hand_offsets: &[usize],
        hash_bytes: &mut dyn FnMut(&[u8]),
    ) {
        #[cfg(not(feature = "random-shogi"))]
        let _ = hand_offsets;
        let start = material.len();
        if !R::TURN_SCHEDULE.is_empty() {
            hash_bytes(b"TurnPhase1");
            hash_bytes(R::TURN_SCHEDULE);
            hash_bytes(&[u8::from(R::DISTINCT_MOVERS)]);
            material.resize(start + R::TURN_SCHEDULE.len(), 0);
            if R::DISTINCT_MOVERS {
                material.resize(material.len() + R::Geometry::SQUARES, 0);
            }
        }
        let squares = R::Geometry::SQUARES;
        let special_rows = match R::SPECIAL {
            Special::Alice => R::PIECES.len() * 2 * squares,
            Special::Tokoyo => 4 * squares,
            Special::Speed => squares,
            Special::Duck => 1,
            _ => 0,
        };
        if special_rows != 0 {
            hash_bytes(b"SpecialState1");
            material.resize(material.len() + special_rows, 0);
        }
        if R::CHESS_HYBRID {
            hash_bytes(b"ChessState1");
            material.resize(material.len() + 2 * squares + 4, 0);
        }
        if R::ALL_IN {
            hash_bytes(b"ForbidReturn1");
            material.resize(material.len() + 2 * squares, 0);
        }
        if R::GO_HYBRID {
            hash_bytes(b"GoStoneReserve1");
        }
        #[cfg(feature = "random-shogi")]
        if R::RANDOM_DESTINATION {
            hash_bytes(b"KingThreat1");
            // Ordinary piece values are ten times too large for this rule, and
            // training does not recover from them: start from the fitted ones.
            random::initial_rows(material, hand_offsets);
        }
    }

    fn state_rows<'a>(
        layout: &'a FeatureLayout<R>,
        position: &'a Position<R>,
        perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        layout
            .turn_rows(&position.state, perspective)
            .chain(layout.special_turn_rows(&position.state, perspective))
            .chain(layout.chess_rows(&position.state, perspective))
            .chain(layout.return_rows(&position.state, perspective))
            .chain(layout.threat_rows(position, perspective))
            .chain(
                position
                    .cells
                    .iter()
                    .enumerate()
                    .filter_map(move |(square, &cell)| {
                        layout.special_board_row(&position.state, square, cell, perspective)
                    }),
            )
    }

    fn bucket(pieces: usize, max_pieces: usize) -> usize {
        if R::NUMBERS.is_some() {
            // Six to ten pieces play on; the third capture ends the game.
            return pieces.saturating_sub(6).min(4);
        }
        ((pieces.saturating_sub(1) * BUCKETS) / max_pieces).min(BUCKETS - 1)
    }
}

const STONE_HAND_SLOTS: usize = 8;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureLayout<R: FeatureRule> {
    rule_id: u32,
    pub feature_hash: u32,
    pub material: Vec<i32>,
    max_pieces: usize,
    /// Width of the `.feat` rows, which the trainer reads.
    row_capacity: usize,
    /// Transformer width of the nets this build loads.
    l1: usize,
    /// The rows repeat for each zone of the own king.
    #[cfg(feature = "minishogi-3d")]
    #[serde(skip_serializing_if = "Option::is_none")]
    king_zones: Option<KingZones>,
    #[serde(skip)]
    hand_offsets: Vec<usize>,
    #[serde(skip)]
    turn_offset: usize,
    #[serde(skip)]
    rule: PhantomData<R>,
}

impl<R: FeatureRule> FeatureLayout<R> {
    pub fn new() -> Result<Self, String> {
        let FeatureCounts {
            multiplier,
            max_pieces,
            max_active,
        } = R::counts();
        if max_pieces == 0 || max_active > row_capacity::<R>() {
            return Err("classical NNUE inventory exceeds feature row capacity".into());
        }
        let mut material = Vec::new();
        let mut hand_offsets = Vec::new();
        // FNV-1a over the layout version, rule, geometry and ordered piece IDs.
        let mut hash = 0x811c9dc5u32;
        let mut hash_bytes = |bytes: &[u8]| {
            for &byte in bytes {
                hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
            }
        };
        hash_bytes(b"ClassicalPieceIds1");
        for n in [
            R::ID,
            R::Geometry::WIDTH as u32,
            R::Geometry::HEIGHT as u32,
            max_pieces as u32,
        ] {
            hash_bytes(&n.to_le_bytes());
        }
        if R::FEATURE_SQUARES != R::Geometry::SQUARES {
            hash_bytes(b"SquareZones1");
            for square in 0..R::Geometry::SQUARES {
                hash_bytes(&(R::feature_square(square) as u16).to_le_bytes());
            }
        }
        for kind in 0..R::FEATURE_KINDS {
            let def = &R::PIECES[R::feature_piece(kind)];
            hash_bytes(def.id.as_bytes());
            hash_bytes(&[0]);
            let neutral = R::NEUTRAL_PIECE.is_some_and(|n| R::PIECES[n.0 as usize].id == def.id);
            let value = if def.royal || neutral { 0 } else { def.value };
            material.extend(std::iter::repeat_n(value, R::FEATURE_SQUARES));
            material.extend(std::iter::repeat_n(-value, R::FEATURE_SQUARES));
        }
        for (index, def) in R::PIECES.iter().enumerate() {
            let stone = R::STONE == Some(PieceId(index as u16));
            let slots = if stone {
                STONE_HAND_SLOTS
            } else if R::in_reserve(PieceId(index as u16)) {
                R::inventory_limit(def.base)
            } else {
                0
            };
            hash_bytes(&(slots as u32).to_le_bytes());
            hand_offsets.push(material.len());
            for sign in [1, -1] {
                material.extend(
                    (1..=slots).map(|n| sign * def.value * if stone { n as i32 } else { 1 }),
                );
            }
        }
        hand_offsets.push(material.len());
        let turn_offset = material.len();
        R::state_features(&mut material, &hand_offsets, &mut hash_bytes);
        if material.len() > usize::from(u16::MAX) + 1 {
            return Err("classical NNUE feature table exceeds u16 indices".into());
        }
        Ok(Self {
            rule_id: R::ID,
            feature_hash: hash,
            material,
            max_pieces,
            row_capacity: row_capacity::<R>(),
            l1: WIDTH,
            #[cfg(feature = "minishogi-3d")]
            king_zones: None,
            hand_offsets,
            turn_offset,
            rule: PhantomData,
        })
    }

    /// The layout whose rows also depend on where the own king stands.
    #[cfg(feature = "minishogi-3d")]
    pub fn with_king_zones() -> Result<Self, String> {
        let mut layout = Self::new()?;
        let king = R::PIECES
            .iter()
            .position(|def| def.royal)
            .ok_or("king zones need a king")?;
        let squares = R::Geometry::SQUARES;
        let zones = KingZones::new(
            layout.material.len(),
            R::FEATURE_KINDS * 2 * squares,
            king * 2 * squares,
        );
        layout.material = layout.material.repeat(KingZones::COUNT);
        for byte in zones.hash_bytes() {
            layout.feature_hash = (layout.feature_hash ^ u32::from(byte)).wrapping_mul(0x01000193);
        }
        layout.king_zones = Some(zones);
        Ok(layout)
    }

    /// How each side looks at the board; its rows change with it.
    #[cfg(feature = "minishogi-3d")]
    #[inline]
    fn king_views(&self, position: &Position<R>) -> [Option<KingView>; 2] {
        let Some(zones) = &self.king_zones else {
            return [None; 2];
        };
        std::array::from_fn(|perspective| {
            let king = position.kinds[zones.king() * 2 + perspective].first();
            Some(zones.view(Self::oriented(king.unwrap_or(0), perspective as u8)))
        })
    }

    #[cfg(feature = "minishogi-3d")]
    #[inline]
    fn viewed(&self, view: Option<KingView>, row: u16) -> u16 {
        match (&self.king_zones, view) {
            (Some(zones), Some(view)) => zones.row(view, row),
            _ => row,
        }
    }

    /// What each row adds to the handcrafted evaluation: `material`, plus the
    /// value of royals (`material` leaves them at 0) and the advance, averaged
    /// over the squares that share the row.
    pub fn handcrafted(&self) -> Vec<i32> {
        let mut values = self.material.clone();
        for kind in 0..R::FEATURE_KINDS {
            let def = &R::PIECES[R::feature_piece(kind)];
            if R::NEUTRAL_PIECE.is_some_and(|n| R::PIECES[n.0 as usize].id == def.id) {
                continue;
            }
            for relative in 0..2 {
                let start = (kind * 2 + relative) * R::FEATURE_SQUARES;
                let mut advance = vec![(0, 0); R::FEATURE_SQUARES];
                for square in 0..R::Geometry::SQUARES {
                    let rank = square % R::LOCAL_RANKS;
                    let ranks = [R::LOCAL_RANKS - 1 - rank, rank][relative];
                    let (sum, count) = &mut advance[R::feature_square(square)];
                    *sum += if def.royal { 0 } else { ranks as i32 * 2 };
                    *count += 1;
                }
                for (zone, (sum, count)) in advance.into_iter().enumerate() {
                    if count > 0 {
                        values[start + zone] =
                            (def.value + sum / count) * if relative == 0 { 1 } else { -1 };
                    }
                }
            }
        }
        values
    }

    #[inline]
    pub(super) fn board_row(square: usize, cell: Cell, perspective: u8) -> u16 {
        let squares = R::Geometry::SQUARES;
        let oriented = if perspective == 0 {
            square
        } else {
            squares - 1 - square
        };
        // A neutral piece (stored as color 0) looks the same from both sides.
        let relative = if R::NEUTRAL_PIECE == Some(cell.piece) {
            0
        } else {
            cell.color ^ perspective
        };
        ((R::feature_kind(cell.piece) * 2 + usize::from(relative)) * R::FEATURE_SQUARES
            + R::feature_square(oriented)) as u16
    }

    #[inline]
    pub(super) fn hand_row(&self, piece: usize, relative_color: u8, slot: u16) -> u16 {
        let start = self.hand_offsets[piece];
        let slots = (self.hand_offsets[piece + 1] - start) / 2;
        debug_assert!(usize::from(slot) < slots);
        (start + usize::from(relative_color) * slots + usize::from(slot)) as u16
    }

    pub fn rows<'a>(
        &'a self,
        position: &'a Position<R>,
        perspective: u8,
    ) -> impl Iterator<Item = u16> + 'a {
        let board = position
            .cells
            .iter()
            .enumerate()
            .filter_map(move |(square, cell)| {
                cell.map(|cell| Self::board_row(square, cell, perspective))
            });
        let hands = (0..R::PIECES.len())
            .filter(|&piece| self.hand_offsets[piece] != self.hand_offsets[piece + 1])
            .flat_map(move |piece| {
                (0..2).flat_map(move |color| {
                    self.hand_slots(piece, position.hands.count(color, PieceId(piece as u16)))
                        .map(move |slot| self.hand_row(piece, color ^ perspective, slot))
                })
            });
        let rows = board
            .chain(hands)
            .chain(R::state_rows(self, position, perspective));
        #[cfg(feature = "minishogi-3d")]
        let rows = {
            let view = self.king_views(position)[usize::from(perspective)];
            rows.map(move |row| self.viewed(view, row))
        };
        rows
    }

    fn hand_slots(&self, piece: usize, count: u16) -> std::ops::Range<u16> {
        if R::STONE == Some(PieceId(piece as u16)) {
            let count = count.min(STONE_HAND_SLOTS as u16);
            return count.saturating_sub(1)..count;
        }
        0..count
    }

    fn oriented(square: usize, perspective: u8) -> usize {
        if perspective == 0 {
            square
        } else {
            R::Geometry::SQUARES - 1 - square
        }
    }

    pub fn bucket(&self, position: &Position<R>) -> usize {
        let pieces = position
            .occupied
            .iter()
            .map(|&bits| bits.count() as usize)
            .sum::<usize>();
        self.bucket_of(pieces)
    }

    #[inline]
    pub(super) fn bucket_of(&self, pieces: usize) -> usize {
        R::bucket(pieces, self.max_pieces)
    }

    /// Report the rows a square leaves and enters, for each perspective.
    #[inline]
    pub(in crate::extended) fn square_changed(
        square: usize,
        old: Option<Cell>,
        new: Option<Cell>,
        change: &mut impl FnMut(usize, u16, bool),
    ) {
        if old != new {
            for perspective in 0..2 {
                for (cell, add) in [(old, false), (new, true)] {
                    if let Some(cell) = cell {
                        let row = Self::board_row(square, cell, perspective);
                        change(perspective as usize, row, add);
                    }
                }
            }
        }
    }
}

impl<R: ClassicalRule> FeatureLayout<R> {
    fn return_rows(&self, state: &R::State, perspective: u8) -> impl Iterator<Item = u16> {
        let squares = R::Geometry::SQUARES;
        R::forbidden_return(state)
            .into_iter()
            .flat_map(move |pair| {
                pair.into_iter().enumerate().map(move |(i, at)| {
                    let square = Position::<R>::idx(at);
                    let square = if perspective == 0 {
                        square
                    } else {
                        squares - 1 - square
                    };
                    (self.turn_offset + i * squares + square) as u16
                })
            })
    }

    #[cfg(feature = "random-shogi")]
    pub(super) fn threat_offset(&self) -> usize {
        self.turn_offset
    }

    /// How likely each king is to be captured by a single random move.
    fn threat_rows(&self, position: &Position<R>, perspective: u8) -> impl Iterator<Item = u16> {
        #[cfg(feature = "random-shogi")]
        {
            // The rules compiled along for tests have no such rows.
            R::RANDOM_DESTINATION
                .then(|| {
                    let threats = random::Board::new(position).position_threats();
                    random::Board::threat_rows(threats, perspective == position.side)
                        .map(|row| (self.threat_offset() + row) as u16)
                })
                .into_iter()
                .flatten()
        }
        #[cfg(not(feature = "random-shogi"))]
        {
            let _ = (position, perspective);
            std::iter::empty()
        }
    }

    fn chess_rows(&self, state: &R::State, perspective: u8) -> impl Iterator<Item = u16> {
        let state = R::CHESS_HYBRID.then(|| R::chess_state(state));
        let squares = R::Geometry::SQUARES;
        let turn = self.turn_offset;
        let mut fresh = state.map_or(0, |s| s.double_step.0);
        let pawn_rows = std::iter::from_fn(move || {
            if fresh == 0 {
                return None;
            }
            let square = fresh.trailing_zeros() as usize;
            fresh &= fresh - 1;
            Some((turn + Self::oriented(square, perspective)) as u16)
        });
        let ep = state.and_then(|s| s.en_passant).map(|at| {
            (turn + squares + Self::oriented(Position::<R>::idx(at), perspective)) as u16
        });
        let castle = state.into_iter().flat_map(move |s| {
            s.castling
                .into_iter()
                .enumerate()
                .filter_map(move |(i, active)| {
                    active.then_some((turn + 2 * squares + 2 * usize::from(perspective) + i) as u16)
                })
        });
        pawn_rows.chain(ep).chain(castle)
    }

    fn turn_rows(&self, state: &R::State, perspective: u8) -> impl Iterator<Item = u16> {
        let phase = (!R::TURN_SCHEDULE.is_empty())
            .then(|| (self.turn_offset + R::turn_phase(state)) as u16);
        let spent = R::spent_squares(state)
            .into_iter()
            .flatten()
            .map(move |at| {
                let square = Position::<R>::idx(at);
                let oriented = if perspective == 0 {
                    square
                } else {
                    R::Geometry::SQUARES - 1 - square
                };
                (self.turn_offset + R::TURN_SCHEDULE.len() + oriented) as u16
            });
        phase.into_iter().chain(spent)
    }

    fn special_board_row(
        &self,
        state: &R::State,
        square: usize,
        cell: Option<Cell>,
        perspective: u8,
    ) -> Option<u16> {
        match R::SPECIAL {
            Special::Alice if R::special(state).board_b.contains(square) => {
                Some(self.turn_offset as u16 + Self::board_row(square, cell?, perspective))
            }
            Special::Tokoyo if R::special(state).native.contains(square) => {
                Some((self.turn_offset + Self::oriented(square, perspective)) as u16)
            }
            _ => None,
        }
    }

    fn special_turn_rows(&self, state: &R::State, perspective: u8) -> impl Iterator<Item = u16> {
        let orient = |at: [u16; 2]| Self::oriented(Position::<R>::idx(at), perspective);
        let rows = match R::SPECIAL {
            Special::Tokoyo => {
                let state = R::special(state);
                [
                    state.designated[perspective as usize].map(orient),
                    state.designated[(perspective ^ 1) as usize].map(orient),
                    state.moving.map(orient),
                ]
            }
            Special::Speed => [R::special(state).moving.map(orient), None, None],
            Special::Duck => [R::special(state).duck_pending.then_some(0), None, None],
            _ => [None; 3],
        };
        rows.into_iter()
            .enumerate()
            .filter_map(move |(index, row)| {
                let offset = if R::SPECIAL == Special::Tokoyo {
                    (1 + index) * R::Geometry::SQUARES
                } else {
                    0
                };
                row.map(|row| (self.turn_offset + offset + row) as u16)
            })
    }

    /// Report the changed rows. With king zones, a side whose `king_views` entry
    /// changes is left out: all of its rows do.
    pub(super) fn update(
        &self,
        before: &Position<R>,
        after: &Position<R>,
        mv: ClassicalMove<R>,
        mut change: impl FnMut(usize, u16, bool),
    ) {
        #[cfg(feature = "minishogi-3d")]
        let views = self.king_views(after);
        #[cfg(feature = "minishogi-3d")]
        let same = {
            let old = self.king_views(before);
            [0, 1].map(|perspective| old[perspective] == views[perspective])
        };
        #[cfg(feature = "minishogi-3d")]
        let mut change = |perspective: usize, row, add| {
            if same[perspective] {
                change(perspective, self.viewed(views[perspective], row), add);
            }
        };
        let mut board = |square: usize| {
            let old = before.cells[square];
            let new = after.cells[square];
            Self::square_changed(square, old, new, &mut change);
            if matches!(R::SPECIAL, Special::Alice | Special::Tokoyo) {
                for perspective in 0..2 {
                    let old = self.special_board_row(&before.state, square, old, perspective);
                    let new = self.special_board_row(&after.state, square, new, perspective);
                    if old != new {
                        if let Some(row) = old {
                            change(perspective as usize, row, false);
                        }
                        if let Some(row) = new {
                            change(perspective as usize, row, true);
                        }
                    }
                }
            }
        };
        if !R::MOVE_EFFECTS.is_empty() {
            // Side effects can change any square and either reserve.
            for square in 0..R::Geometry::SQUARES {
                board(square);
            }
            for color in 0..2 {
                self.hand_update(before, after, color, &mut change);
            }
            return;
        }
        if before.shrinks_next() {
            // The move and the vanishing rim can change any square.
            for square in 0..R::Geometry::SQUARES {
                board(square);
            }
            self.hand_update(before, after, before.side, &mut change);
            return;
        }
        match mv {
            ClassicalMove::Drop { to, .. } | ClassicalMove::MirrorDrop { to, .. } => {
                board(Position::<R>::idx(to))
            }
            ClassicalMove::Pass { .. } | ClassicalMove::Designate { .. } => {}
            // A checker capture removes the jumped pieces, which are not on the path.
            ClassicalMove::Move { .. } if R::CHECKER => {
                for square in 0..after.cells.len() {
                    board(square);
                }
            }
            ClassicalMove::Move { from, path, .. } => {
                let source = Position::<R>::idx(from);
                board(source);
                if R::CHESS_HYBRID {
                    let to = Position::<R>::idx(path[0]);
                    if let Some(victim) = before.en_passant_victim(source, to) {
                        board(victim);
                    }
                    if let Some((rook_from, rook_to)) = before.castle_rook(source, to) {
                        board(rook_from);
                        board(rook_to);
                    }
                }
                for (i, &at) in path.iter().enumerate() {
                    if at != from && !path[..i].contains(&at) {
                        board(Position::<R>::idx(at));
                    }
                }
            }
        }
        if R::HASAMI || R::GO_HYBRID && before.side == 1 {
            let opponent = (before.side ^ 1) as usize;
            let mut removed =
                before.occupied[opponent].intersection(after.occupied[opponent].complement());
            // A direct capture was already handled by the destination update.
            if R::GO_HYBRID {
                removed.remove(Position::<R>::idx(mv.destination()));
            }
            while let Some(square) = removed.pop_first() {
                board(square);
            }
        }
        if R::CHESS_HYBRID && before.state != after.state {
            for perspective in 0..2 {
                for row in self.chess_rows(&before.state, perspective) {
                    change(perspective as usize, row, false);
                }
                for row in self.chess_rows(&after.state, perspective) {
                    change(perspective as usize, row, true);
                }
            }
        }
        if !R::TURN_SCHEDULE.is_empty() {
            for perspective in 0..2 {
                for row in self.turn_rows(&before.state, perspective) {
                    change(perspective as usize, row, false);
                }
                for row in self.turn_rows(&after.state, perspective) {
                    change(perspective as usize, row, true);
                }
            }
        }
        if matches!(R::SPECIAL, Special::Speed | Special::Tokoyo | Special::Duck) {
            for perspective in 0..2 {
                for row in self.special_turn_rows(&before.state, perspective) {
                    change(perspective as usize, row, false);
                }
                for row in self.special_turn_rows(&after.state, perspective) {
                    change(perspective as usize, row, true);
                }
            }
        }
        if R::ALL_IN && before.state != after.state {
            for perspective in 0..2 {
                for row in self.return_rows(&before.state, perspective) {
                    change(perspective as usize, row, false);
                }
                for row in self.return_rows(&after.state, perspective) {
                    change(perspective as usize, row, true);
                }
            }
        }
        if R::RANDOM_DESTINATION {
            for perspective in 0..2 {
                for row in self.threat_rows(before, perspective) {
                    change(perspective as usize, row, false);
                }
                for row in self.threat_rows(after, perspective) {
                    change(perspective as usize, row, true);
                }
            }
        }
        if R::Hands::ENABLED {
            let color = if R::ALL_IN || R::KOKOSE {
                match mv {
                    ClassicalMove::Move { from, .. } => {
                        before.cells[Position::<R>::idx(from)].unwrap().color
                    }
                    _ => mv.drop_color(before.active_color()),
                }
            } else {
                before.side
            };
            let colors = if R::SPECIAL == Special::Hanno { 2 } else { 1 };
            for color in (0..colors).map(|i| color ^ i) {
                self.hand_update(before, after, color, &mut change);
            }
        }
    }

    fn hand_update(
        &self,
        before: &Position<R>,
        after: &Position<R>,
        color: u8,
        change: &mut impl FnMut(usize, u16, bool),
    ) {
        if !R::Hands::ENABLED {
            return;
        }
        for piece in 0..R::PIECES.len() {
            if self.hand_offsets[piece] == self.hand_offsets[piece + 1] {
                continue;
            }
            let id = PieceId(piece as u16);
            let old = before.hands.count(color, id);
            let new = after.hands.count(color, id);
            if R::UNLIMITED_RESERVE == Some(id) {
                let old = self.hand_slots(piece, old);
                let new = self.hand_slots(piece, new);
                if old != new {
                    for perspective in 0..2 {
                        for slot in old.clone() {
                            change(
                                perspective as usize,
                                self.hand_row(piece, color ^ perspective, slot),
                                false,
                            );
                        }
                        for slot in new.clone() {
                            change(
                                perspective as usize,
                                self.hand_row(piece, color ^ perspective, slot),
                                true,
                            );
                        }
                    }
                }
                continue;
            }
            for slot in old.min(new)..old.max(new) {
                for perspective in 0..2 {
                    change(
                        perspective as usize,
                        self.hand_row(piece, color ^ perspective, slot),
                        new > old,
                    );
                }
            }
        }
    }
}

/// Inference with the classical feature layout. The runtime owns the weights.
pub trait Network<R: FeatureRule> {
    type Accumulator: Copy + core::fmt::Debug + Eq + 'static;
    fn layout(&self) -> &FeatureLayout<R>;
    fn empty(&self) -> Self::Accumulator;
    fn update(&self, acc: &mut Self::Accumulator, row: u16, add: bool);
    fn evaluate(&self, acc: &[Self::Accumulator; 2], side: u8, bucket: usize) -> i32;
    /// `acc` with the `[removed, added]` rows of each perspective changed.
    fn changed(
        &self,
        acc: &[Self::Accumulator; 2],
        rows: [[&[u16]; 2]; 2],
    ) -> [Self::Accumulator; 2] {
        let mut acc = *acc;
        for (acc, rows) in acc.iter_mut().zip(rows) {
            for (rows, add) in rows.into_iter().zip([false, true]) {
                for &row in rows {
                    self.update(acc, row, add);
                }
            }
        }
        acc
    }
    /// `evaluate` on `changed`, which need not be materialized.
    fn evaluate_changed(
        &self,
        acc: &[Self::Accumulator; 2],
        rows: [[&[u16]; 2]; 2],
        side: u8,
        bucket: usize,
    ) -> i32 {
        self.evaluate(&self.changed(acc, rows), side, bucket)
    }
}

fn refresh<R: FeatureRule, N: Network<R>>(
    model: &N,
    position: &Position<R>,
) -> [N::Accumulator; 2] {
    std::array::from_fn(|perspective| refresh_side(model, position, perspective as u8))
}

fn refresh_side<R: FeatureRule, N: Network<R>>(
    model: &N,
    position: &Position<R>,
    perspective: u8,
) -> N::Accumulator {
    let mut acc = model.empty();
    for row in model.layout().rows(position, perspective) {
        model.update(&mut acc, row, true);
    }
    acc
}

pub fn evaluate<R: FeatureRule, N: Network<R>>(model: &N, position: &Position<R>) -> i32 {
    model.evaluate(
        &refresh(model, position),
        position.side,
        model.layout().bucket(position),
    )
}

/// A JSON engine game whose moves report the features they change.
pub(in crate::extended) trait FeatureGame: SearchGame {
    type Rule: FeatureRule;
    fn position(&self) -> &Position<Self::Rule>;
    /// The score of a decided endgame, used instead of the network's.
    fn decided_score(&self) -> Option<i32>;
    /// Push `mv` and report the rows it changed.
    fn push_changes(
        &mut self,
        layout: &FeatureLayout<Self::Rule>,
        mv: Self::Move,
        change: &mut impl FnMut(usize, u16, bool),
    );
}

impl<R: ClassicalRule> FeatureGame for ClassicalGame<R> {
    type Rule = R;
    fn position(&self) -> &Position<R> {
        self.current()
    }
    fn decided_score(&self) -> Option<i32> {
        self.current().decided_evaluate()
    }
    fn push_changes(
        &mut self,
        layout: &FeatureLayout<R>,
        mv: ClassicalMove<R>,
        change: &mut impl FnMut(usize, u16, bool),
    ) {
        let parent = self.history.len() - 1;
        self.push(mv);
        layout.update(&self.history[parent], self.current(), mv, change);
    }
}

struct NnueGame<'a, G: FeatureGame, N: Network<G::Rule>> {
    game: &'a mut G,
    model: &'a N,
    stack: Vec<[N::Accumulator; 2]>,
}

impl<G: FeatureGame, N: Network<G::Rule>> SearchGame for NnueGame<'_, G, N> {
    type Move = G::Move;
    const SCHEMA: u8 = G::SCHEMA;
    const REDUCE_QUIET_MOVES: bool = G::REDUCE_QUIET_MOVES;
    const STAGED_MOVES: bool = G::STAGED_MOVES;
    const FORCES_CAPTURE: bool = G::FORCES_CAPTURE;
    const MAY_FORCE_TACTICS: bool = G::MAY_FORCE_TACTICS;
    const NO_MOVE_LOSES: bool = G::NO_MOVE_LOSES;
    const MAY_KEEP_SIDE: bool = G::MAY_KEEP_SIDE;

    fn finish_turn_in_quiescence(&self, left: u8) -> bool {
        self.game.finish_turn_in_quiescence(left)
    }

    fn depth_one_ends_mid_turn(&self) -> bool {
        self.game.depth_one_ends_mid_turn()
    }

    fn all_moves_quiet(&self) -> bool {
        self.game.all_moves_quiet()
    }

    fn quiescence_turn_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        self.game.quiescence_turn_moves(stop)
    }
    fn turn_previous(&self) -> Option<u32> {
        self.game.turn_previous()
    }
    fn reorders_turn(&self, mv: Self::Move) -> bool {
        self.game.reorders_turn(mv)
    }

    fn moves(&self, limit: usize, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        self.game.moves(limit, stop)
    }
    fn root_turn(&self, mv: Self::Move) -> Vec<Self::Move> {
        self.game.root_turn(mv)
    }
    fn outcome(&self, stop: &mut dyn FnMut() -> bool) -> Option<Outcome> {
        self.game.outcome(stop)
    }
    fn side(&self) -> u8 {
        self.game.side()
    }
    fn evaluate(&self) -> i32 {
        if let Some(score) = self.game.decided_score() {
            return score;
        }
        self.model.evaluate(
            self.stack.last().unwrap(),
            self.side(),
            self.model.layout().bucket(self.game.position()),
        )
    }
    fn push(&mut self, mv: Self::Move) {
        let mut acc = *self.stack.last().unwrap();
        #[cfg(feature = "minishogi-3d")]
        let old_views = self.model.layout().king_views(self.game.position());
        self.game
            .push_changes(self.model.layout(), mv, &mut |perspective, row, add| {
                self.model.update(&mut acc[perspective], row, add);
            });
        #[cfg(feature = "minishogi-3d")]
        {
            let position = self.game.position();
            let views = self.model.layout().king_views(position);
            for perspective in 0..2 {
                if views[perspective] != old_views[perspective] {
                    acc[perspective] = refresh_side(self.model, position, perspective as u8);
                }
            }
        }
        #[cfg(test)]
        assert_eq!(acc, refresh(self.model, self.game.position()));
        self.stack.push(acc);
    }
    fn pop(&mut self) {
        self.game.pop();
        self.stack.pop();
        #[cfg(test)]
        assert_eq!(
            *self.stack.last().unwrap(),
            refresh(self.model, self.game.position())
        );
    }
    fn key(&self) -> u64 {
        self.game.key()
    }
    fn position_key(&self) -> u64 {
        self.game.position_key()
    }
    fn history_key(&self, mv: Self::Move) -> Option<u32> {
        self.game.history_key(mv)
    }
    fn reducible(&self, mv: Self::Move) -> bool {
        self.game.reducible(mv)
    }
    fn mover_value(&self, mv: Self::Move) -> i32 {
        self.game.mover_value(mv)
    }
    fn loses_exchange(&self, mv: Self::Move, margin: i32) -> bool {
        self.game.loses_exchange(mv, margin)
    }
    fn landing(&self, mv: Self::Move) -> Option<[u16; 2]> {
        self.game.landing(mv)
    }
    fn captures_royal(&self, mv: Self::Move) -> bool {
        self.game.captures_royal(mv)
    }
    fn push_null(&mut self) -> bool {
        // Passing changes no feature, only the side to move.
        let pushed = self.game.push_null();
        if pushed {
            self.stack.push(*self.stack.last().unwrap());
        }
        pushed
    }
    fn pop_null(&mut self) {
        self.game.pop_null();
        self.stack.pop();
    }
    fn tactical_moves_onto(
        &self,
        landing: [u16; 2],
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<Self::Move>> {
        self.game.tactical_moves_onto(landing, stop)
    }
    fn tactical_moves(&self, stop: &mut dyn FnMut() -> bool) -> Option<Vec<Self::Move>> {
        self.game.tactical_moves(stop)
    }
    fn requires_tactical_move(&self) -> bool {
        self.game.requires_tactical_move()
    }
    fn capture_value(&self, mv: Self::Move) -> i32 {
        self.game.capture_value(mv)
    }
    fn promotion(mv: Self::Move) -> bool {
        G::promotion(mv)
    }
    fn quiet_for_reduction(&self, mv: Self::Move) -> bool {
        self.game.quiet_for_reduction(mv)
    }
    fn royal_threatened(&self, side: u8) -> bool {
        self.game.royal_threatened(side)
    }
}

/// Search with the network's evaluation from the current position.
pub(in crate::extended) fn search_game<G: FeatureGame, N: Network<G::Rule>>(
    game: &mut G,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
    model: &N,
) -> Result<SearchResult<G::Move>, String> {
    let root = refresh(model, game.position());
    let mut game = NnueGame {
        game,
        model,
        stack: vec![root],
    };
    search::search_position(&mut game, max_depth, timeout_ms, node_budget, None)
}

impl<R: ClassicalRule> ClassicalGame<R> {
    pub fn side_to_move(&self) -> u8 {
        self.side()
    }

    pub fn search_with_nnue<N: Network<R>>(
        &mut self,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
        model: &N,
    ) -> Result<SearchResult<ClassicalMove<R>>, String> {
        #[cfg(feature = "random-shogi")]
        if R::RANDOM_DESTINATION {
            let eval = random::NetworkEval {
                model,
                rule: PhantomData,
            };
            return random::search(self, &eval, max_depth, timeout_ms, node_budget);
        }
        search_game(self, max_depth, timeout_ms, node_budget, model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::extended::compiled::{self, Selected};

    struct Sentinel(FeatureLayout<Selected>);

    // Two 256-wide digits of the u16 row, so every feature index has its own pair.
    impl Network<Selected> for Sentinel {
        type Accumulator = [i16; 512];

        fn layout(&self) -> &FeatureLayout<Selected> {
            &self.0
        }
        fn empty(&self) -> Self::Accumulator {
            [0; 512]
        }
        fn update(&self, acc: &mut Self::Accumulator, row: u16, add: bool) {
            let row = usize::from(row);
            acc[row % 256] += if add { 1 } else { -1 };
            acc[256 + row / 256] += if add { 1 } else { -1 };
        }
        fn evaluate(&self, _: &[Self::Accumulator; 2], _: u8, _: usize) -> i32 {
            0
        }
    }

    #[cfg(feature = "kaku")]
    #[test]
    fn preserves_the_existing_no_hand_model_layout() {
        let layout = FeatureLayout::<Selected>::new().unwrap();
        let game = compiled::CompiledGame::start();
        assert_eq!(layout.feature_hash, 0x5394_73b6);
        assert_eq!(layout.bucket(game.current()), 3);
    }

    /// Random games through every rule-specific turn (promotion, drops,
    /// lion double moves, flips, forced captures): `push` and `pop` assert
    /// that the updated accumulators equal a full refresh.
    #[test]
    fn random_games_keep_accumulators_in_sync() {
        accumulators_stay_in_sync(FeatureLayout::new().unwrap());
    }

    #[cfg(feature = "minishogi-3d")]
    #[test]
    fn accumulators_follow_the_king_zones() {
        accumulators_stay_in_sync(FeatureLayout::with_king_zones().unwrap());
    }

    fn accumulators_stay_in_sync(layout: FeatureLayout<Selected>) {
        use rand::{SeedableRng, rngs::StdRng, seq::IndexedRandom};
        let model = Sentinel(layout);
        #[cfg(feature = "shoshogi")]
        use compiled::v3 as compiled;
        #[cfg(feature = "chushogi")]
        use compiled::v3 as compiled;
        let start = compiled::CompiledGame::parse(&compiled::start_position_json()).unwrap();
        let mut rng = StdRng::seed_from_u64(7);
        // Debug move generation also exercises the slow check oracle per candidate.
        let (games, plies) = if row_capacity::<Selected>() > 255 {
            (2, 16)
        } else if LARGE {
            // The large rules re-check every generated move in test builds.
            (6, 160)
        } else {
            (24, 160)
        };
        for _ in 0..games {
            let mut game = start.clone();
            let root = refresh(&model, game.current());
            let mut wrapped = NnueGame {
                game: &mut game,
                model: &model,
                stack: vec![root],
            };
            let mut depth = 0;
            for _ in 0..plies {
                if SearchGame::outcome(&*wrapped.game, &mut || false).unwrap() != Outcome::ONGOING {
                    break;
                }
                let moves = wrapped.game.moves();
                let Some(&mv) = moves.choose(&mut rng) else {
                    break;
                };
                wrapped.push(mv);
                depth += 1;
                assert!(
                    model.0.rows(wrapped.game.current(), 0).count() <= row_capacity::<Selected>()
                );
            }
            for _ in 0..depth {
                wrapped.pop();
            }
            assert_eq!(wrapped.stack, vec![root]);
        }
    }

    /// Captured knights change kind, so one side can hold all four as one piece.
    #[test]
    #[cfg(feature = "happokei")]
    fn converted_knights_fit_in_one_hand() {
        let position = |knights: u16| {
            serde_json::json!({
                "schemaVersion":3,"ruleId":Selected::ID,"position":{
                    "sideToMove":0,"pieces":[
                        {"at":[5,9],"piece":"ah","color":0},
                        {"at":[5,1],"piece":"ah","color":1},
                        {"at":[4,4],"piece":"aa","color":0},
                        {"at":[4,3],"piece":"be","color":1}
                    ],"hands":[{"ac":knights},{}],"state":{}
                }
            })
            .to_string()
        };
        // Together with the one on the board, the fifth knight is one too many.
        assert!(ClassicalGame::<Selected>::parse(&position(4)).is_err());
        let model = Sentinel(FeatureLayout::new().unwrap());
        let mut game = ClassicalGame::<Selected>::parse(&position(3)).unwrap();
        let root = refresh(&model, game.current());
        let mut wrapped = NnueGame {
            game: &mut game,
            model: &model,
            stack: vec![root],
        };
        let capture = wrapped.game.moves().into_iter().find(
            |mv| matches!(mv, ClassicalMove::Move { from: [4,4], path, .. } if path[..] == [[4,3]]),
        );
        wrapped.push(capture.unwrap());
        let knight = Selected::PIECES.iter().position(|p| p.id == "ac").unwrap();
        let current = wrapped.game.current();
        assert_eq!(current.hands.count(0, PieceId(knight as u16)), 4);
        let rows: std::collections::BTreeSet<_> = model.0.rows(current, 0).collect();
        assert_eq!(rows.len(), model.0.rows(current, 0).count());
        assert!(rows.contains(&model.0.hand_row(knight, 0, 3)));
        wrapped.pop();
        assert_eq!(wrapped.stack, vec![root]);
    }

    #[test]
    #[cfg(any(feature = "narazu", feature = "queen-king"))]
    fn features_and_accumulators_follow_capture_and_drop() {
        let royal_id = if cfg!(feature = "narazu") { "ah" } else { "yk" };
        let promotes = cfg!(feature = "queen-king");
        let model = Sentinel(FeatureLayout::new().unwrap());
        #[cfg(feature = "shoshogi")]
        use compiled::v3 as compiled;
        let start = compiled::CompiledGame::parse(&compiled::start_position_json()).unwrap();
        let black: std::collections::BTreeSet<_> = model.0.rows(start.current(), 0).collect();
        let white: std::collections::BTreeSet<_> = model.0.rows(start.current(), 1).collect();
        assert_eq!(black.len(), 40);
        assert_eq!(black, white);
        assert_eq!(model.0.bucket(start.current()), 7);
        let royal = start.current().cells[Position::<Selected>::idx([5, 9])].unwrap();
        assert_eq!(Position::<Selected>::def(royal).id, royal_id);
        assert!(black.contains(&FeatureLayout::<Selected>::board_row(
            Position::<Selected>::idx([5, 9]),
            royal,
            0
        )));

        let position = serde_json::json!({
            "schemaVersion":3,"ruleId":Selected::ID,"position":{
                "sideToMove":0,"pieces":[
                    {"at":[1,9],"piece":royal_id,"color":0},
                    {"at":[9,2],"piece":royal_id,"color":1},
                    {"at":[4,4],"piece":"aa","color":0},
                    {"at":[4,3],"piece":"ad","color":1}
                ],"hands":[{"ad":2},{}],"state":{}
            }
        });
        let mut game = ClassicalGame::<Selected>::parse(&position.to_string()).unwrap();
        let starting_state = refresh(&model, game.current());
        let mut wrapped = NnueGame {
            game: &mut game,
            model: &model,
            stack: vec![starting_state],
        };
        let capture = wrapped.game.moves().into_iter().find(|mv| {
            matches!(mv, ClassicalMove::Move { from: [4,4], path, promotion, .. } if path[..] == [[4,3]] && *promotion == promotes)
        }).unwrap();
        wrapped.push(capture);
        let reply = wrapped
            .game
            .moves()
            .into_iter()
            .find(|mv| matches!(mv, ClassicalMove::Move { path, .. } if path[..] == [[9,3]]))
            .unwrap();
        wrapped.push(reply);
        let drop = wrapped
            .game
            .moves()
            .into_iter()
            .find(|mv| matches!(mv, ClassicalMove::Drop { .. }))
            .unwrap();
        wrapped.push(drop);
        for _ in 0..3 {
            wrapped.pop();
        }
        assert_eq!(wrapped.stack, vec![starting_state]);
        assert_eq!(wrapped.game.history.len(), 1);
    }
}
