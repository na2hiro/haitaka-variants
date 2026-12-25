//! Stateful two-player rules from Shogitter.
use super::*;
use haitaka_types::fixed_bitboard::ScalarBitBoard;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    None,
    Alice,
    Speed,
    Tokoyo,
    Hanno,
    Duck,
}

const EXTRA: PieceId = PieceId(14);
const KIRIN: PieceId = EXTRA;
const LION: PieceId = PieceId(15);
const DUCK: PieceId = EXTRA;
const ANTI_KING: PieceId = EXTRA;
const KING_ID: PieceId = PieceId(7);
const PAWN: PieceId = PieceId(0);
const STANDARD: &[PieceDef] = SHO_PIECES.split_at(14).0;
const INVENTORY: &[usize] = &[9, 2, 2, 2, 1, 1, 2, 1];
const EXTRA_INVENTORY: &[usize] = &[18, 4, 4, 4, 2, 2, 4, 2, 2];
const DUCK_INVENTORY: &[usize] = &[18, 4, 4, 4, 2, 2, 4, 2, 1];

type Bits = ScalarBitBoard<u128, 81>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<[u16; 2]>", into = "Vec<[u16; 2]>")]
pub(super) struct Squares(pub(super) u128);

impl Squares {
    fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub(super) fn contains(self, square: usize) -> bool {
        self.0 & (1 << square) != 0
    }

    pub(super) fn set(&mut self, square: usize, present: bool) {
        self.0 &= !(1 << square);
        self.0 |= u128::from(present) << square;
    }
}

impl TryFrom<Vec<[u16; 2]>> for Squares {
    type Error = &'static str;

    fn try_from(coordinates: Vec<[u16; 2]>) -> Result<Self, Self::Error> {
        let mut mask = Self::default();
        for [file, rank] in coordinates {
            if !(1..=9).contains(&file) || !(1..=9).contains(&rank) {
                return Err("state coordinate outside board");
            }
            let square = usize::from((file - 1) * 9 + rank - 1);
            if mask.contains(square) {
                return Err("duplicate state coordinate");
            }
            mask.set(square, true);
        }
        Ok(mask)
    }
}

impl From<Squares> for Vec<[u16; 2]> {
    fn from(mask: Squares) -> Self {
        let mut squares = Bits::new(mask.0);
        std::iter::from_fn(|| squares.pop_first())
            .map(|square| [(square / 9 + 1) as u16, (square % 9 + 1) as u16])
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SpecialState {
    #[serde(skip_serializing_if = "Squares::is_empty")]
    pub(super) board_b: Squares,
    #[serde(skip_serializing_if = "Squares::is_empty")]
    pub(super) native: Squares,
    #[serde(skip_serializing_if = "no_designates")]
    pub(super) designated: [Option<[u16; 2]>; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) moving: Option<[u16; 2]>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) duck_pending: bool,
}

fn no_designates(designated: &[Option<[u16; 2]>; 2]) -> bool {
    *designated == [None; 2]
}

impl PositionState for SpecialState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        // Only the active rule's fields are populated. Fixed separators
        // distinguish coordinates belonging to different state fields.
        for (tag, mask) in [(1, self.board_b), (2, self.native)] {
            if !mask.is_empty() {
                add(tag);
                mask.0.to_le_bytes()[..11]
                    .iter()
                    .copied()
                    .for_each(&mut *add);
            }
        }
        for (tag, at) in (3..).zip(self.designated.into_iter().chain([self.moving])) {
            if let Some([file, rank]) = at {
                add(tag);
                add(file as u8);
                add(rank as u8);
            }
        }
        if self.duck_pending {
            add(6);
        }
    }
}

const HANNO: &[PieceDef] = &with_extra(piece!("bm", KING, &[], None, 8, false, 0, 400));
const DUCK_PIECES: &[PieceDef] = &with_extra(piece!("1g", &[], &[], None, 8, false, 0, 0));
const KIRIN_STEPS: &[(isize, isize)] = &[
    (-2, 0),
    (-1, -1),
    (-1, 1),
    (0, -2),
    (0, 2),
    (1, -1),
    (1, 1),
    (2, 0),
];
const TOKOYO: &[PieceDef] = &{
    let mut pieces = [piece!("dh", LION_STEPS, &[], None, 8, false, 0, 1800); 16];
    let mut i = 0;
    while i < 14 {
        pieces[i] = STANDARD[i];
        i += 1;
    }
    pieces[14] = piece!("co", KIRIN_STEPS, &[], Some(LION), 8, false, 0, 700);
    pieces
};

const fn with_extra(extra: PieceDef) -> [PieceDef; 15] {
    let mut pieces = [extra; 15];
    let mut i = 0;
    while i < 14 {
        pieces[i] = STANDARD[i];
        i += 1;
    }
    pieces
}

fn small_piece(piece: PieceId) -> bool {
    matches!(piece.0, 0..=3 | 6 | 8..=11)
}

macro_rules! special_rule {
    ($name:ident, $label:literal, $id:literal, $kind:ident, $pieces:expr, $inventory:expr, $multiplier:literal) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $name;

        impl CaptureRoyalRule for $name {
            type Geometry = Rect<9, 9>;
            type State = SpecialState;
            type Hands = Hands<16>;
            type Placement = ClassicalPiece;
            atom_tables!(9, 9, true);
            const ID: u32 = $id;
            const PIECES: &'static [PieceDef] = $pieces;
            const INVENTORY: &'static [usize] = $inventory;
            const INVENTORY_MULTIPLIER: usize = $multiplier;
            const PROMOTION_RANKS: usize = 3;
            const CACHE_ROYALS: bool = true;
            const ALLOW_NO_ROYALS: bool = matches!(Self::SPECIAL, Special::Tokoyo);
            const NEUTRAL_PIECE: Option<PieceId> = if matches!(Self::SPECIAL, Special::Duck) {
                Some(DUCK)
            } else {
                None
            };

            fn file_limit(piece: PieceId) -> usize {
                usize::from(piece == PAWN)
            }
            fn capture_return(piece: PieceId) -> Option<PieceId> {
                match Self::SPECIAL {
                    Special::Tokoyo if matches!(piece, KING_ID | KIRIN | LION) => None,
                    Special::Hanno if piece == ANTI_KING => None,
                    Special::Duck if piece == DUCK => Some(DUCK),
                    _ => Some(PieceId(Self::PIECES[piece.0 as usize].base as u16)),
                }
            }
            fn capture_allowed(mover: PieceId, victim: PieceId, _: u8) -> bool {
                match Self::SPECIAL {
                    Special::Hanno => mover != ANTI_KING && victim != ANTI_KING,
                    Special::Duck => victim != DUCK,
                    _ => true,
                }
            }
            fn initial() -> Vec<ClassicalPiece> {
                let mut pieces = standard_initial(9, false);
                for (kind, at, color) in match Self::SPECIAL {
                    Special::Tokoyo => &[("co", [5, 8], 0), ("co", [5, 2], 1)][..],
                    Special::Hanno => &[("bm", [5, 2], 0), ("bm", [5, 8], 1)][..],
                    _ => &[],
                } {
                    pieces.push(ClassicalPiece::make(*at, kind, *color, None));
                }
                pieces
            }
            fn validate_position(position: &Position<Self>) -> Result<(), String> {
                position.validate_special()
            }
        }

        impl ClassicalRule for $name {
            const NAME: &'static str = $label;
            const SPECIAL: Special = Special::$kind;
            const FORCED: bool = false;
            const CHECK: bool = matches!(Self::SPECIAL, Special::Hanno);
            const STALEMATE: bool = false;
            const NO_MOVE_LOSES: bool = Self::CHECK;
            // A mated Speed side can still step, but never ends its turn.
            const STUCK_LOSES: bool = Self::CHECK || matches!(Self::SPECIAL, Special::Speed);
            const ONLY_KINGS: bool = false;
            const LION: bool = false;
            const UCHIFU: Option<PieceId> = if Self::CHECK { Some(PAWN) } else { None };
            const BITBOARD_MOVEGEN: bool = true;
            const SORTED_MOVES: bool = true;

            fn mirror_board(state: &SpecialState) -> Bits {
                Bits::new(state.board_b.0)
            }

            fn special(state: &SpecialState) -> &SpecialState {
                state
            }
            fn special_mut(state: &mut SpecialState) -> &mut SpecialState {
                state
            }

            fn initial_state() -> SpecialState {
                let mut state = SpecialState::default();
                for p in Self::initial() {
                    let square = Position::<Self>::idx(p.at);
                    if Self::SPECIAL == Special::Alice && p.color == 1 {
                        state.board_b.set(square, true);
                    }
                    if Self::SPECIAL == Special::Tokoyo
                        && matches!(p.piece.as_str(), "aa" | "ab" | "ac" | "ad" | "ae")
                    {
                        state.native.set(square, true);
                    }
                }
                state
            }

            fn initial_hands() -> [BTreeMap<String, u16>; 2] {
                if Self::SPECIAL == Special::Duck {
                    [BTreeMap::from([("1g".into(), 1)]), BTreeMap::new()]
                } else {
                    Default::default()
                }
            }

            fn droppable(piece: PieceId) -> bool {
                piece != KING_ID
                    && !(Self::SPECIAL == Special::Hanno && piece == ANTI_KING)
                    && Self::capture_return(piece) == Some(piece)
            }

            fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
                None
            }
        }
    };
}

special_rule!(Alice, "alice", 142, Alice, STANDARD, INVENTORY, 2);
special_rule!(Speed, "speed", 66, Speed, STANDARD, INVENTORY, 2);
special_rule!(Tokoyo, "tokoyo", 140, Tokoyo, TOKOYO, EXTRA_INVENTORY, 1);
special_rule!(Hanno, "hanno", 150, Hanno, HANNO, EXTRA_INVENTORY, 1);
special_rule!(Duck, "duck", 171, Duck, DUCK_PIECES, DUCK_INVENTORY, 1);

impl<R: ClassicalRule> Position<R> {
    fn validate_special(&self) -> Result<(), String> {
        let state = R::special(&self.state);
        for color in 0..2 {
            if self.royals(color) > 1
                || (R::SPECIAL == Special::Hanno
                    && self.kinds[usize::from(ANTI_KING.0) * 2 + color as usize].count() > 1)
                || (R::SPECIAL == Special::Tokoyo
                    && self.kinds[usize::from(KIRIN.0) * 2 + color as usize]
                        .union(self.kinds[usize::from(LION.0) * 2 + color as usize])
                        .count()
                        > 1)
            {
                return Err("duplicate royal or unique piece".into());
            }
        }
        for (used, rule) in [
            (!state.board_b.is_empty(), Special::Alice),
            (
                !state.native.is_empty() || !no_designates(&state.designated),
                Special::Tokoyo,
            ),
            (
                state.moving.is_some() && R::SPECIAL != Special::Tokoyo,
                Special::Speed,
            ),
            (state.duck_pending, Special::Duck),
        ] {
            if used && R::SPECIAL != rule {
                return Err("state field belongs to another rule".into());
            }
        }
        if let Some(at) = state.moving {
            if !self.cells[Self::index(at)?].is_some_and(|c| {
                c.color == self.side && (R::SPECIAL != Special::Tokoyo || c.piece == LION)
            }) {
                return Err("moving must locate an eligible piece of the side to move".into());
            }
        }
        if R::SPECIAL == Special::Duck
            && (self.hands.count(1, DUCK) != 0
                || (self.duck_square().is_none()
                    && self.royals(0) != 0
                    && self.royals(1) != 0
                    && (self.side != 0 || self.hands.count(0, DUCK) != 1)))
        {
            return Err("an unplaced duck belongs to the first player's reserve".into());
        }
        for square in 0..self.cells.len() {
            if (state.board_b.contains(square) && self.cells[square].is_none())
                || (state.native.contains(square)
                    && !self.cells[square].is_some_and(|c| small_piece(c.piece)))
            {
                return Err("state mask must locate qualifying board pieces".into());
            }
        }
        for (color, at) in (0..2).zip(state.designated) {
            if let Some(at) = at {
                let square = Self::index(at)?;
                if self.royals(color) != 0
                    || !state.native.contains(square)
                    || !self.cells[square].is_some_and(|c| c.color == color)
                {
                    return Err("designated royal must be an eligible piece of a side without its original king".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn mirror(&self, square: usize) -> bool {
        R::special(&self.state).board_b.contains(square)
    }

    pub(super) fn alice_file_allowed(&self, piece: PieceId, to: usize, mirror: bool) -> bool {
        if piece != PAWN {
            return true;
        }
        let atoms = R::atoms().unwrap();
        let board_b = R::mirror_board(&self.state);
        let world = if mirror {
            board_b
        } else {
            board_b.complement()
        };
        self.kinds[self.side as usize]
            .intersection(world)
            .intersection(atoms.file_mask(to / 9))
            .first()
            .is_none()
    }

    // Pieces on the other board are transparent to rays but cannot be landed on.
    pub(super) fn alice_destinations(
        &self,
        from: usize,
        c: Cell,
    ) -> <R::Geometry as BoardGeometry>::Bits {
        let occupied = self.occupied[0].union(self.occupied[1]);
        let board_b = R::mirror_board(&self.state);
        let other = if self.mirror(from) {
            occupied.intersection(board_b.complement())
        } else {
            board_b
        };
        R::atoms()
            .unwrap()
            .attacks(
                c.piece,
                c.color,
                from,
                occupied.intersection(other.complement()),
            )
            .intersection(other.complement())
    }

    pub(super) fn duck_square(&self) -> Option<usize> {
        self.kinds[usize::from(DUCK.0) * 2].first()
    }

    pub(super) fn special_sources(
        &self,
        mut pieces: <R::Geometry as BoardGeometry>::Bits,
    ) -> <R::Geometry as BoardGeometry>::Bits {
        if matches!(R::SPECIAL, Special::Speed | Special::Tokoyo)
            && let Some(at) = R::special(&self.state).moving
        {
            return <R::Geometry as BoardGeometry>::Bits::EMPTY.with(Self::idx(at));
        }
        if R::SPECIAL == Special::Duck
            && let Some(duck) = self.duck_square()
        {
            pieces.remove(duck);
        }
        pieces
    }

    pub(super) fn continuing_speed(&self) -> bool {
        R::SPECIAL == Special::Speed && R::special(&self.state).moving.is_some()
    }

    pub(super) fn continuing_tokoyo(&self) -> bool {
        R::SPECIAL == Special::Tokoyo && R::special(&self.state).moving.is_some()
    }

    pub(super) fn tokoyo_lion_reach(&self, from: usize) -> <R::Geometry as BoardGeometry>::Bits {
        R::atoms().unwrap().attacks(
            KING_ID,
            self.side,
            from,
            <R::Geometry as BoardGeometry>::Bits::EMPTY,
        )
    }

    fn nomination_color(&self) -> Option<u8> {
        if self.tokoyo_nomination(self.side) {
            Some(self.side)
        } else if self.continuing_tokoyo() && self.tokoyo_nomination(self.side ^ 1) {
            Some(self.side ^ 1)
        } else {
            None
        }
    }

    pub(super) fn tokoyo_nomination(&self, color: u8) -> bool {
        self.royals(color) == 0
            && R::special(&self.state).designated[color as usize].is_none()
            && self.kinds[usize::from(KIRIN.0) * 2 + color as usize]
                .first()
                .is_some()
            && self.tokoyo_candidates(color).first().is_some()
    }

    fn tokoyo_candidates(&self, color: u8) -> <R::Geometry as BoardGeometry>::Bits {
        let mut candidates = self.occupied[color as usize];
        let mut out = <R::Geometry as BoardGeometry>::Bits::EMPTY;
        while let Some(square) = candidates.pop_first() {
            if R::special(&self.state).native.contains(square) {
                out.insert(square);
            }
        }
        out
    }

    pub(super) fn tokoyo_outcome(&self) -> Outcome {
        for color in 0..2 {
            if self.royals(color) == 0
                && R::special(&self.state).designated[color as usize].is_none()
                && !self.tokoyo_nomination(color)
            {
                return Outcome::win(color ^ 1);
            }
        }
        Outcome::ONGOING
    }

    pub(super) fn mandatory_special(&self) -> bool {
        match R::SPECIAL {
            Special::Duck => R::special(&self.state).duck_pending,
            Special::Tokoyo => self.nomination_color().is_some(),
            _ => false,
        }
    }

    pub(super) fn special_actions(
        &self,
        limit: usize,
        keep: Option<&dyn Fn(ClassicalMove<R>) -> bool>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<Vec<ClassicalMove<R>>> {
        if stop() {
            return None;
        }
        let mut moves = Vec::with_capacity(limit.min(48));
        let mut push = |mv| {
            if keep.is_none_or(|test| test(mv)) {
                moves.push(mv);
            }
            moves.len() == limit
        };
        if R::SPECIAL == Special::Tokoyo {
            let mut candidates = self.tokoyo_candidates(self.nomination_color().unwrap());
            while let Some(square) = candidates.pop_first() {
                if push(ClassicalMove::Designate {
                    schema_version: 3,
                    at: Self::at(square),
                }) {
                    break;
                }
            }
        } else {
            let duck = self.duck_square().map(Self::at);
            let mut empty = self.occupied[0].union(self.occupied[1]).complement();
            while let Some(square) = empty.pop_first() {
                let to = Self::at(square);
                let mv = match duck {
                    Some(from) => ClassicalMove::board(from, Path::one(to), false),
                    None => ClassicalMove::drop(DUCK, to),
                };
                if push(mv) {
                    break;
                }
            }
        }
        Some(moves)
    }

    /// Extra board/turn state is updated together with the ordinary cell changes.
    pub(super) fn special_before_hop(&mut self, from: usize, to: usize) {
        if R::SPECIAL == Special::Alice {
            let state = R::special_mut(&mut self.state);
            let mirror = !state.board_b.contains(from);
            state.board_b.set(from, false);
            state.board_b.set(to, mirror);
        } else if R::SPECIAL == Special::Tokoyo {
            let side = self.side as usize;
            let state = R::special_mut(&mut self.state);
            let native = state.native.contains(from);
            state.native.set(from, false);
            state.native.set(to, native);
            if state.designated[side ^ 1] == Some(Self::at(to)) {
                state.designated[side ^ 1] = None;
            }
            if state.designated[side] == Some(Self::at(from)) {
                state.designated[side] = Some(Self::at(to));
            }
        }
    }

    pub(super) fn special_next_side(&mut self, mv: ClassicalMove<R>, capture: bool) -> u8 {
        if R::SPECIAL == Special::Tokoyo {
            if matches!(mv, ClassicalMove::Designate { .. }) {
                return self.side;
            }
            let moving = match mv {
                ClassicalMove::Move {
                    from,
                    path,
                    promotion: false,
                    ..
                } if !self.continuing_tokoyo() && self.tokoyo_outcome() == Outcome::ONGOING => {
                    let to = path[0];
                    let adjacent = from[0].abs_diff(to[0]).max(from[1].abs_diff(to[1])) == 1;
                    (adjacent && self.cells[Self::idx(to)].is_some_and(|c| c.piece == LION))
                        .then_some(to)
                }
                _ => None,
            };
            R::special_mut(&mut self.state).moving = moving;
            return self.side ^ u8::from(moving.is_none());
        }
        let state = R::special_mut(&mut self.state);
        match R::SPECIAL {
            Special::Speed => {
                state.moving = match mv {
                    ClassicalMove::Move {
                        path,
                        promotion: false,
                        ..
                    } if !capture => path.last().copied(),
                    _ => None,
                };
                self.side ^ u8::from(state.moving.is_none())
            }
            Special::Duck => {
                state.duck_pending =
                    !state.duck_pending && self.royal_counts[(self.side ^ 1) as usize] != 0;
                self.side ^ u8::from(!state.duck_pending)
            }
            _ => self.side ^ 1,
        }
    }

    pub(super) fn repetition_check(&self, color: u8) -> bool {
        if R::SPECIAL == Special::Hanno {
            self.classical_attacked_by::<false>(color)
        } else {
            self.classical_attacked(color)
        }
    }

    pub(super) fn special_threatened(&self, color: u8) -> bool {
        let atoms = R::atoms().unwrap();
        let occupied = self.occupied[0].union(self.occupied[1]);
        let king = self.kinds[usize::from(KING_ID.0) * 2 + color as usize];
        // Speed's player in the middle of a turn cannot capture.
        if R::SPECIAL == Special::Speed && self.side != color && self.continuing_speed() {
            return false;
        }
        let royal = king.first().or_else(|| {
            (R::SPECIAL == Special::Tokoyo)
                .then(|| R::special(&self.state).designated[color as usize].map(Self::idx))
                .flatten()
        });
        let checked = royal.is_some_and(|to| {
            if R::SPECIAL == Special::Alice {
                let mut enemies = self.occupied[(color ^ 1) as usize];
                while let Some(from) = enemies.pop_first() {
                    if self
                        .alice_destinations(from, self.cells[from].unwrap())
                        .contains(to)
                    {
                        return true;
                    }
                }
                return false;
            }
            atoms.any_unrestricted_attacker_where::<false>(
                &self.kinds,
                &self.cells,
                color,
                to,
                occupied,
                |piece| R::SPECIAL != Special::Hanno || piece != ANTI_KING,
            )
        });
        if R::SPECIAL != Special::Hanno || checked {
            return checked;
        }
        let anti_king = self.kinds[usize::from(ANTI_KING.0) * 2 + color as usize];
        anti_king.first().is_some_and(|to| {
            !atoms.any_unrestricted_attacker_where::<false>(
                &self.kinds,
                &self.cells,
                color,
                to,
                occupied,
                |piece| !matches!(piece, PAWN | ANTI_KING),
            )
        })
    }

    pub(super) fn special_check_legal(
        &self,
        mv: ClassicalMove<R>,
        scratch: &mut Scratch<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        let (from, to, piece) = match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                ..
            } => {
                let from = Self::idx(from);
                let to = Self::idx(path[0]);
                let mover = self.cells[from].unwrap();
                let piece = if promotion {
                    Self::def(mover).promotion.unwrap()
                } else {
                    mover.piece
                };
                if R::SPECIAL == Special::Speed && !promotion && self.cells[to].is_none() {
                    return Some(!self.dead_destination(to, mover));
                }
                (Some(from), to, piece)
            }
            ClassicalMove::Drop { piece, to, .. } => (None, Self::idx(to), piece.id),
            _ => unreachable!(),
        };
        if !self.classical_simple_file(from, to, piece) {
            return Some(false);
        }
        let board = scratch.board.get_or_insert_with(|| self.clone());
        board.classical_place(self, mv);
        let legal = !board.special_threatened(self.side);
        let pawn_check = legal
            && R::SPECIAL == Special::Hanno
            && from.is_none()
            && piece == PAWN
            && board.special_threatened(self.side ^ 1);
        board.classical_unplace(self, mv);
        if pawn_check {
            let next = self.classical_apply(mv);
            return Some(!next.classical_moves(1, stop)?.is_empty());
        }
        Some(legal)
    }

    pub(super) fn set_mirror(&mut self, at: usize) {
        R::special_mut(&mut self.state).board_b.set(at, true);
    }

    pub(super) fn nominate(&mut self, at: [u16; 2]) {
        let color = self.cells[Self::idx(at)].unwrap().color;
        R::special_mut(&mut self.state).designated[color as usize] = Some(at);
    }
}
