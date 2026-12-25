//! Asymmetric Shogitter rules 104 and 167.
use super::special::Squares;
use super::*;

type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;
const STONE: PieceId = PieceId(14);
pub(super) const CHESS_PAWN: PieceId = PieceId(14);
const ROOK: PieceId = PieceId(17);
const CHESS_KING: PieceId = PieceId(19);
const CASTLE_KING: [u16; 2] = [5, 1];
const CASTLE_ROOKS: [[u16; 2]; 2] = [[2, 1], [9, 1]];
const KNIGHT: &[(isize, isize)] = &[
    (-2, -1),
    (-2, 1),
    (-1, -2),
    (-1, 2),
    (1, -2),
    (1, 2),
    (2, -1),
    (2, 1),
];

const fn with_shogi<const N: usize>(mut pieces: [PieceDef; N]) -> [PieceDef; N] {
    let mut id = 0;
    while id < 14 {
        pieces[id] = SHO_PIECES[id];
        id += 1;
    }
    pieces
}

const GO_PIECES: &[PieceDef] = &with_shogi([piece!("yn", &[], &[], None, 8, false, 0, 60); 15]);
const CHESS_PIECES: &[PieceDef] = &{
    let mut pieces = with_shogi([SHO_PIECES[0]; 24]);
    pieces[14] = piece!(
        "ki",
        &[(-1, -1), (1, -1)],
        &[],
        Some(PieceId(20)),
        8,
        false,
        1,
        100
    );
    pieces[15] = piece!("kk", KNIGHT, &[], None, 9, false, 0, 400);
    pieces[16] = piece!("ud", &[], DIAG, None, 10, false, 0, 750);
    pieces[17] = piece!("vo", &[], ORTH, None, 11, false, 0, 900);
    pieces[18] = piece!("yk", &[], KING, None, 12, false, 0, 1450);
    pieces[19] = piece!("yl", KING, &[], None, 13, true, 0, 2000);
    pieces[20] = piece!("0h", &[], KING, None, 8, false, 0, 1450);
    pieces[21] = piece!("0i", &[], ORTH, None, 8, false, 0, 900);
    pieces[22] = piece!("0j", &[], DIAG, None, 8, false, 0, 750);
    pieces[23] = piece!("0k", KNIGHT, &[], None, 8, false, 0, 400);
    pieces
};
const CHESS_RESERVES: [PieceId; 14] = [
    PieceId(0),
    PieceId(1),
    PieceId(2),
    PieceId(3),
    PieceId(4),
    PieceId(5),
    PieceId(6),
    PieceId(7),
    CHESS_PAWN,
    PieceId(15),
    PieceId(16),
    ROOK,
    PieceId(18),
    CHESS_KING,
];
const SHOGI_INVENTORY: &[usize] = &[9, 2, 2, 2, 1, 1, 2, 2];
const CHESS_INVENTORY: &[usize] = &[9, 2, 2, 2, 1, 1, 2, 1, 8, 2, 2, 2, 1, 1];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ChessPromotion {
    #[serde(rename = "0h")]
    Queen,
    #[serde(rename = "0i")]
    Rook,
    #[serde(rename = "0j")]
    Bishop,
    #[serde(rename = "0k")]
    Knight,
}

impl ChessPromotion {
    pub(super) const ALL: [Self; 4] = [Self::Queen, Self::Rook, Self::Bishop, Self::Knight];

    pub(super) fn piece(self) -> PieceId {
        PieceId(20 + self as u16)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ChessState {
    pub(super) double_step: Squares,
    /// Rights for the original rooks on files 2 and 9, in that order.
    pub(super) castling: [bool; 2],
    pub(super) en_passant: Option<[u16; 2]>,
}

impl PositionState for ChessState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        self.double_step.0.to_le_bytes()[..11]
            .iter()
            .copied()
            .for_each(&mut *add);
        add(u8::from(self.castling[0]) | (u8::from(self.castling[1]) << 1));
        if let Some([file, rank]) = self.en_passant {
            add(file as u8);
            add(rank as u8);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShogiVsChess;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShogiVsGo;

impl CaptureRoyalRule for ShogiVsChess {
    type Geometry = Rect<9, 9>;
    type State = ChessState;
    type Hands = Hands<24>;
    type Placement = ClassicalPiece;
    atom_tables!(9, 9, true);
    const CACHE_ROYALS: bool = true;
    const ID: u32 = 167;
    const PREPARE_STEP_SOURCES: bool = true;
    const PIECES: &'static [PieceDef] = CHESS_PIECES;
    const INVENTORY: &'static [usize] = CHESS_INVENTORY;
    const INVENTORY_MULTIPLIER: usize = 1;
    const PROMOTION_RANKS: usize = 3;

    fn initial() -> Vec<ClassicalPiece> {
        let mut pieces = standard_initial(9, false);
        pieces.retain(|p| p.color == 0);
        for (i, kind) in ["vo", "kk", "ud", "yl", "yk", "ud", "kk", "vo"]
            .into_iter()
            .enumerate()
        {
            let file = i as u16 + 2;
            pieces.push(ClassicalPiece::make([file, 1], kind, 1, None));
            pieces.push(ClassicalPiece::make([file, 2], "ki", 1, None));
        }
        pieces
    }

    fn file_limit(piece: PieceId) -> usize {
        usize::from(piece == PieceId(0))
    }

    fn capture_return(piece: PieceId) -> Option<PieceId> {
        Some(CHESS_RESERVES[Self::PIECES[piece.0 as usize].base])
    }

    fn validate_position(position: &Position<Self>) -> Result<(), String> {
        let state = &position.state;
        let valid_piece = |at, piece, color| {
            position.cells[Position::<Self>::idx(at)] == Some(Cell { piece, color })
        };
        for at in Vec::<[u16; 2]>::from(state.double_step) {
            if !position.cells[Position::<Self>::idx(at)].is_some_and(|c| c.piece == CHESS_PAWN) {
                return Err("doubleStep must mark chess pawns".into());
            }
        }
        for (active, rook) in state.castling.into_iter().zip(CASTLE_ROOKS) {
            if active && !(valid_piece(CASTLE_KING, CHESS_KING, 1) && valid_piece(rook, ROOK, 1)) {
                return Err("castling rights require the original king and rook squares".into());
            }
        }
        if let Some(at) = state.en_passant {
            let square = Position::<Self>::index(at)?;
            let direction = if position.side == 0 { 1 } else { -1 };
            let before = Self::Geometry::offset(square, 0, -direction);
            let after = Self::Geometry::offset(square, 0, direction);
            if position.cells[square].is_some()
                || !before.is_some_and(|i| position.cells[i].is_none())
                || !after.is_some_and(|i| {
                    !state.double_step.contains(i)
                        && position.cells[i]
                            == Some(Cell {
                                piece: CHESS_PAWN,
                                color: position.side ^ 1,
                            })
                })
            {
                return Err("invalid enPassant square".into());
            }
        }
        Ok(())
    }
}

impl ClassicalRule for ShogiVsChess {
    const NAME: &'static str = "shogi-vs-chess";
    const CHESS_HYBRID: bool = true;
    const FORCED: bool = false;
    const CHECK: bool = true;
    const STALEMATE: bool = false;
    const NO_MOVE_LOSES: bool = false;
    const ONLY_KINGS: bool = false;
    const LION: bool = false;
    const UCHIFU: Option<PieceId> = Some(PieceId(0));
    const BITBOARD_MOVEGEN: bool = true;
    const SORTED_MOVES: bool = true;
    const UNRESTRICTED_CHECK_ATTACKS: bool = true;

    fn initial_state() -> ChessState {
        let mut state = ChessState {
            castling: [true; 2],
            ..ChessState::default()
        };
        for file in 2..=9 {
            state
                .double_step
                .set(Position::<Self>::idx([file, 2]), true);
        }
        state
    }

    fn chess_state(state: &Self::State) -> &ChessState {
        state
    }
    fn chess_state_mut(state: &mut Self::State) -> &mut ChessState {
        state
    }

    fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        None
    }
}

impl CaptureRoyalRule for ShogiVsGo {
    type Geometry = Rect<9, 9>;
    type State = ClassicalState;
    type Hands = Hands<15>;
    type Placement = ClassicalPiece;
    atom_tables!(9, 9, true);
    const CACHE_ROYALS: bool = true;
    const PREPARE_EFFECT_MASKS: bool = true;
    const ID: u32 = 104;
    const PIECES: &'static [PieceDef] = GO_PIECES;
    const INVENTORY: &'static [usize] = SHOGI_INVENTORY;
    const INVENTORY_MULTIPLIER: usize = 1;
    const UNLIMITED_RESERVE: Option<PieceId> = Some(STONE);
    const PROMOTION_RANKS: usize = 3;

    fn initial() -> Vec<ClassicalPiece> {
        let mut pieces = standard_initial(9, false);
        pieces.retain(|p| p.color == 0);
        pieces.push(ClassicalPiece::make([5, 1], "ah", 1, None));
        for file in 1..=9 {
            if file != 5 {
                pieces.push(ClassicalPiece::make([file, 1], "yn", 1, None));
            }
            pieces.push(ClassicalPiece::make([file, 3], "yn", 1, None));
        }
        for file in [2, 8] {
            pieces.push(ClassicalPiece::make([file, 2], "yn", 1, None));
        }
        pieces
    }

    fn file_limit(piece: PieceId) -> usize {
        usize::from(piece == PieceId(0))
    }

    fn capture_return(piece: PieceId) -> Option<PieceId> {
        Some(if piece == STONE {
            STONE
        } else {
            PieceId(Self::PIECES[piece.0 as usize].base as u16)
        })
    }

    fn validate_position(position: &Position<Self>) -> Result<(), String> {
        if position.hands.count(1, STONE) != 1 {
            return Err("the Go side's infinite stone reserve is represented by one yn".into());
        }
        Ok(())
    }
}

impl ClassicalRule for ShogiVsGo {
    const NAME: &'static str = "shogi-vs-go";
    const GO_HYBRID: bool = true;
    const FORCED: bool = false;
    const CHECK: bool = false;
    const STALEMATE: bool = false;
    const NO_MOVE_LOSES: bool = false;
    const ONLY_KINGS: bool = false;
    const LION: bool = false;
    const UCHIFU: Option<PieceId> = None;
    const BITBOARD_MOVEGEN: bool = true;
    const SORTED_MOVES: bool = true;

    fn initial_hands() -> [BTreeMap<String, u16>; 2] {
        [BTreeMap::new(), BTreeMap::from([("yn".into(), 1)])]
    }

    fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        None
    }
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn chess_destinations<const TACTICAL: bool>(
        &self,
        from: usize,
        cell: Cell,
        mut reach: Bits<R>,
    ) -> Bits<R> {
        let state = R::chess_state(&self.state);
        if cell.piece == CHESS_PAWN {
            let direction = if cell.color == 0 { -1 } else { 1 };
            let mut targets = reach.intersection(self.occupied[(cell.color ^ 1) as usize]);
            if let Some(at) = state.en_passant {
                let to = Self::idx(at);
                if reach.contains(to) {
                    targets.insert(to);
                }
            }
            if let Some(one) =
                R::Geometry::offset(from, 0, direction).filter(|&i| self.cells[i].is_none())
            {
                if !TACTICAL || self.relative_rank(one, cell.color) == 0 {
                    targets.insert(one);
                }
                if state.double_step.contains(from)
                    && let Some(two) =
                        R::Geometry::offset(one, 0, direction).filter(|&i| self.cells[i].is_none())
                {
                    if !TACTICAL || self.relative_rank(two, cell.color) == 0 {
                        targets.insert(two);
                    }
                }
            }
            return targets;
        }
        if TACTICAL || cell.piece != CHESS_KING || cell.color != 1 || from != Self::idx(CASTLE_KING)
        {
            return reach;
        }
        for ((active, [rook, _]), (through, end)) in state
            .castling
            .into_iter()
            .zip(CASTLE_ROOKS)
            .zip([(4, 3), (6, 7)])
        {
            if !active
                || ((rook.min(5) + 1)..rook.max(5))
                    .any(|file| self.cells[Self::idx([file, 1])].is_some())
            {
                continue;
            }
            let end = Self::idx([end, 1]);
            if [from, Self::idx([through, 1]), end]
                .into_iter()
                .all(|to| !self.chess_attacked_square(to, cell))
            {
                reach.insert(end);
            }
        }
        reach
    }

    fn chess_attacked_square(&self, to: usize, king: Cell) -> bool {
        let mut enemies = self.occupied[(king.color ^ 1) as usize];
        while let Some(from) = enemies.pop_first() {
            if self.classical_attacks_square(from, self.cells[from].unwrap(), to) {
                return true;
            }
        }
        false
    }

    pub(super) fn en_passant_victim(&self, from: usize, to: usize) -> Option<usize> {
        if self.cells[from].unwrap().piece != CHESS_PAWN
            || R::chess_state(&self.state).en_passant != Some(Self::at(to))
        {
            return None;
        }
        let [file, rank] = Self::at(from);
        let [target_file, _] = Self::at(to);
        (file != target_file).then(|| Self::idx([target_file, rank]))
    }

    pub(super) fn castle_rook(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        if self.cells[from].unwrap().piece != CHESS_KING || from != Self::idx(CASTLE_KING) {
            return None;
        }
        match Self::at(to) {
            [3, 1] => Some((Self::idx(CASTLE_ROOKS[0]), Self::idx([4, 1]))),
            [7, 1] => Some((Self::idx(CASTLE_ROOKS[1]), Self::idx([6, 1]))),
            _ => None,
        }
    }

    pub(super) fn chess_play_board(&mut self, from: usize, to: usize) {
        let mover = self.cells[from].unwrap();
        let victim = self.en_passant_victim(from, to).unwrap_or(to);
        if let Some((rook_from, rook_to)) = self.castle_rook(from, to) {
            self.classical_hop(rook_from, rook_to);
        }
        self.classical_hop_capture::<true>(from, to, victim);
        let [file, rank] = Self::at(from);
        let [_, to_rank] = Self::at(to);
        let state = R::chess_state_mut(&mut self.state);
        state.en_passant =
            (mover.piece == CHESS_PAWN && rank.abs_diff(to_rank) == 2 && !matches!(to_rank, 1 | 9))
                .then_some([file, (rank + to_rank) / 2]);
        state.double_step.set(from, false);
        state.double_step.set(to, false);
        if from == Self::idx(CASTLE_KING) || to == Self::idx(CASTLE_KING) {
            state.castling = [false; 2];
        }
        for (active, at) in state.castling.iter_mut().zip(CASTLE_ROOKS) {
            let square = Self::idx(at);
            *active &= from != square && to != square;
        }
    }

    fn go_surrounded(&self, at: usize, friends: Bits<R>, empty: Bits<R>) -> Bits<R> {
        let atoms = R::atoms().unwrap();
        let mut group = Bits::<R>::EMPTY.with(at);
        let mut queue = group;
        while let Some(square) = queue.pop_first() {
            let adjacent = atoms.orthogonal(square);
            if adjacent.intersection(empty) != Bits::<R>::EMPTY {
                return Bits::<R>::EMPTY;
            }
            let unseen = adjacent
                .intersection(friends)
                .intersection(group.complement());
            queue = queue.union(unseen);
            group = group.union(unseen);
        }
        group
    }

    /// A placement can capture only at the sole liberty of an enemy group.
    /// Moving there can reopen a liberty at the source, so validate moves separately.
    pub(super) fn go_atari_targets(&self, empty: Bits<R>) -> Bits<R> {
        let atoms = R::atoms().unwrap();
        let mut remaining = self.occupied[0];
        let mut targets = Bits::<R>::EMPTY;
        while let Some(at) = remaining.pop_first() {
            let mut group = Bits::<R>::EMPTY.with(at);
            let mut liberties = Bits::<R>::EMPTY;
            while let Some(square) = group.pop_first() {
                let adjacent = atoms.orthogonal(square);
                liberties = liberties.union(adjacent.intersection(empty));
                let unvisited = adjacent.intersection(remaining);
                group = group.union(unvisited);
                remaining = remaining.intersection(unvisited.complement());
            }
            if liberties.count() == 1 {
                targets = targets.union(liberties);
            }
        }
        targets
    }

    pub(super) fn go_legal_shogi_action(&self, mv: ClassicalMove<R>) -> bool {
        let [mut shogi, mut go] = self.occupied;
        let (color, to) = match mv {
            ClassicalMove::Move { from, path, .. } => {
                let to = Self::idx(path[0]);
                shogi = shogi.without(Self::idx(from)).with(to);
                go.remove(to);
                (0, to)
            }
            ClassicalMove::Drop { piece, to, .. } => {
                let to = Self::idx(to);
                // Shogitter flips a captured stone before checking its liberties.
                if piece.id == STONE {
                    go.insert(to);
                    (1, to)
                } else {
                    shogi.insert(to);
                    (0, to)
                }
            }
            _ => unreachable!(),
        };
        let empty = shogi.union(go).complement();
        let friendly = if color == 0 { shogi } else { go };
        self.go_surrounded(to, friendly, empty) == Bits::<R>::EMPTY
    }

    pub(super) fn go_victims(&self, from: Option<usize>, to: usize) -> Bits<R> {
        let mut friends = self.occupied[1].with(to);
        if let Some(from) = from {
            friends.remove(from);
        }
        let enemies = self.occupied[0].without(to);
        let empty = friends.union(enemies).complement();
        let mut adjacent = R::atoms().unwrap().orthogonal(to).intersection(enemies);
        let mut victims = Bits::<R>::EMPTY;
        while let Some(at) = adjacent.pop_first() {
            let group = self.go_surrounded(at, enemies, empty);
            victims = victims.union(group);
            adjacent = adjacent.intersection(group.complement());
        }
        victims
    }

    pub(super) fn go_capture(&mut self, from: Option<usize>, to: usize) {
        let mut victims = self.go_victims(from, to);
        while let Some(at) = victims.pop_first() {
            let cell = self.cells[at].unwrap();
            let id = R::captured_reserve(cell.piece, cell.color).unwrap();
            self.classical_add_reserve::<true>(1, id);
            self.set_cell(at, None);
        }
    }

    pub(super) fn go_capture_value(&self, mv: ClassicalMove<R>) -> i32 {
        let (from, to) = match mv {
            ClassicalMove::Move { from, path, .. } => (Some(Self::idx(from)), Self::idx(path[0])),
            ClassicalMove::Drop { to, .. } => (None, Self::idx(to)),
            _ => unreachable!(),
        };
        let mut value = self.cells[to].map_or(0, |c| Self::def(c).value);
        if self.side == 1 {
            let mut victims = self.go_victims(from, to);
            while let Some(at) = victims.pop_first() {
                value += Self::def(self.cells[at].unwrap()).value;
            }
        }
        value
    }
}

#[cfg(all(test, feature = "classical-nnue"))]
mod tests;
