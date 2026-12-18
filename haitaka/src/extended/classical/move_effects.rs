//! Before-move, capture, and after-move effects for completed single-hop turns.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveEffect {
    Gravity,
    Coin,
    Kiruke,
    Reversi,
    AntiKiruke,
    Donden,
    Underwater,
    Nuclear,
    Epoxy,
    Atomic,
}

#[derive(Clone, Copy, Debug)]
pub enum EffectNifu {
    None,
    Destination,
    Whole,
    Penalty,
}

type Bits<R> = <<R as CaptureRoyalRule>::Geometry as BoardGeometry>::Bits;
const PAWN: PieceId = PieceId(0);
const KING_ID: PieceId = PieceId(7);

#[derive(Clone, Copy)]
struct Landing {
    from: Option<usize>,
    to: usize,
    mover: Cell,
}

impl<R: ClassicalRule> Position<R> {
    fn effect_landing(&self, mv: ClassicalMove<R>) -> Landing {
        match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                ..
            } => {
                debug_assert_eq!(path.len(), 1);
                let from = Self::idx(from);
                let mut mover = self.cells[from].unwrap();
                if promotion {
                    mover.piece = Self::def(mover).promotion.unwrap();
                }
                Landing {
                    from: Some(from),
                    to: Self::idx(path[0]),
                    mover,
                }
            }
            ClassicalMove::Drop { piece, to, .. } => Landing {
                from: None,
                to: Self::idx(to),
                mover: Cell {
                    piece: piece.id,
                    color: self.side,
                },
            },
        }
    }

    fn all_occupied(&self) -> Bits<R> {
        self.occupied[0].union(self.occupied[1])
    }

    fn effect_atoms() -> &'static atoms::Atoms<R::Geometry> {
        R::atoms().expect("move effects use precomputed movement tables")
    }

    fn coin_square(&self) -> Option<usize> {
        self.kinds[R::NEUTRAL_PIECE.unwrap().0 as usize * 2].first()
    }

    pub(super) fn effect_targets<const TACTICAL: bool>(
        &self,
        from: usize,
        c: Cell,
        epoxy_group: Option<Bits<R>>,
        out: &mut Vec<usize>,
    ) {
        let mut targets = self.effect_attacks(from, c, epoxy_group);
        if TACTICAL && targets != Bits::<R>::EMPTY {
            let enemies = self.occupied[(c.color ^ 1) as usize];
            let promotions = Self::effect_atoms().promotion_zone(c.color);
            if Self::def(c).promotion.is_none() {
                targets = targets.intersection(enemies);
            } else if !promotions.contains(from) {
                targets = targets.intersection(enemies.union(promotions));
            }
        }
        while let Some(to) = targets.pop_first() {
            out.push(to);
        }
    }

    fn effect_attacks(&self, from: usize, c: Cell, epoxy_group: Option<Bits<R>>) -> Bits<R> {
        let mut blockers = self.all_occupied();
        let mut friends = self.occupied[c.color as usize];
        if R::NEUTRAL_PIECE == Some(c.piece) {
            return Bits::<R>::EMPTY;
        }
        if R::NEUTRAL_PIECE.is_some()
            && let Some(coin) = self.coin_square()
        {
            blockers.remove(coin);
            friends.remove(coin);
        }
        if R::MOVE_EFFECTS.contains(&MoveEffect::Epoxy) && !Self::def(c).rays.is_empty() {
            // Glued pieces move with the source, so they do not stop its rays.
            let group = epoxy_group.unwrap_or_else(|| self.epoxied(from));
            blockers = blockers.intersection(group.complement());
        }
        Self::effect_atoms()
            .attacks(c.piece, c.color, from, blockers)
            .intersection(friends.complement())
    }

    pub(super) fn effect_attacked(&self, color: u8) -> bool {
        let royal = self.kinds[KING_ID.0 as usize * 2 + color as usize];
        let mut enemies = self.occupied[(color ^ 1) as usize];
        while let Some(from) = enemies.pop_first() {
            if self
                .effect_attacks(from, self.cells[from].unwrap(), None)
                .intersection(royal)
                != Bits::<R>::EMPTY
            {
                return true;
            }
        }
        false
    }

    pub(super) fn effect_capture_outcome(&self) -> Outcome {
        if !R::MOVE_EFFECTS.is_empty() {
            let black_missing = self.royals(0) == 0;
            let white_missing = self.royals(1) == 0;
            let penalty = R::effect_loser(&self.state);
            return match (
                black_missing || penalty == Some(0),
                white_missing || penalty == Some(1),
            ) {
                (true, true) => Outcome::DRAW,
                (true, false) => Outcome::win(1),
                (false, true) => Outcome::win(0),
                (false, false) => Outcome::ONGOING,
            };
        }
        self.capture_outcome()
    }

    pub(super) fn effect_move_legal(&self, mv: ClassicalMove<R>, scratch: &mut Scratch<R>) -> bool {
        let Landing { from, to, mover } = self.effect_landing(mv);
        if from.is_none()
            && !matches!(R::EFFECT_NIFU, EffectNifu::None)
            && mover.piece == PAWN
            && self.pawns_in_file(mover.color, to / R::Geometry::HEIGHT) != 0
        {
            // Shogitter filters pawn drops on the original board before executing them.
            return false;
        }
        match R::MOVE_EFFECTS {
            [MoveEffect::Gravity | MoveEffect::Reversi | MoveEffect::Nuclear] => return true,
            [MoveEffect::Atomic] if from.is_some() && self.cells[to].is_some() => {
                return self.atomic_allowed(to, mover);
            }
            [MoveEffect::Atomic | MoveEffect::Kiruke] => {
                return self.unchanged_pawn_file(to, mover);
            }
            [MoveEffect::Coin] => {
                return self.unchanged_pawn_file(to, mover)
                    && from.zip(self.coin_square()).is_none_or(|(from, coin)| {
                        Self::translated(coin, from, to).is_some_and(|dest| {
                            dest != to && (dest == from || self.cells[dest].is_none())
                        })
                    });
            }
            [MoveEffect::AntiKiruke | MoveEffect::Underwater] if mover.piece != PAWN => {
                return true;
            }
            [MoveEffect::AntiKiruke] if self.cells[to].is_none() => {
                return self.unchanged_pawn_file(to, mover);
            }
            [MoveEffect::Underwater] if from.is_none() => return true,
            [MoveEffect::Underwater] if self.unchanged_pawn_file(to, mover) => return true,
            [MoveEffect::Donden] => {
                let can_add_nifu = from.is_some()
                    && self
                        .donden_target(to, mover.color)
                        .is_some_and(|(_, other)| mover.piece == PAWN || other.piece == PAWN);
                if !can_add_nifu && !self.has_nifu(scratch) {
                    return true;
                }
            }
            [MoveEffect::Epoxy] => {
                let has_nifu = self.has_nifu(scratch);
                let Some(from) = from else {
                    return !has_nifu;
                };
                let group = scratch.epoxy_group.unwrap_or_else(|| self.epoxied(from));
                let legal = self.epoxy_legal(from, to, mover, group, has_nifu);
                #[cfg(test)]
                {
                    let mut copy = self.clone();
                    assert_eq!(legal, copy.play_with_effects::<false>(mv, Some(group)));
                }
                return legal;
            }
            _ => {}
        }
        let next = scratch.board.get_or_insert_with(|| self.clone());
        next.clone_from(self);
        next.play_with_effects::<false>(mv, scratch.epoxy_group)
    }

    /// Called on a disposable scratch position or a position whose move has
    /// already passed legality. Scratch writes skip material and hashing.
    pub(super) fn play_with_effects<const KEY: bool>(
        &mut self,
        mv: ClassicalMove<R>,
        epoxy_group: Option<Bits<R>>,
    ) -> bool {
        let Landing { from, to, mover } = self.effect_landing(mv);
        let mut coin = None;
        // All effects here are for the 9×9 board. A glued component contains
        // at most the 40 pieces of the initial inventory.
        let mut glued = [(0, mover); 40];
        let mut glued_count = 0;

        if let Some(from) = from {
            for effect in R::MOVE_EFFECTS {
                match effect {
                    MoveEffect::Coin => {
                        coin = self.coin_square().map(|at| (at, self.cells[at].unwrap()));
                        if let Some((at, _)) = coin {
                            self.put_cell::<KEY>(at, None);
                        }
                    }
                    MoveEffect::Epoxy => {
                        let mut group = epoxy_group
                            .unwrap_or_else(|| self.epoxied(from))
                            .without(from);
                        while let Some(at) = group.pop_first() {
                            glued[glued_count] = (at, self.cells[at].unwrap());
                            glued_count += 1;
                            self.put_cell::<KEY>(at, None);
                        }
                    }
                    _ => {}
                }
            }
            self.put_cell::<KEY>(from, None);
        } else if KEY {
            let reserve = R::drop_hand(mover.piece);
            self.set_hand(self.side, reserve, self.hands.count(self.side, reserve) - 1);
        }

        let mut captured = self.cells[to].is_some();
        if let Some(victim) = self.cells[to] {
            if victim.color == mover.color || R::NEUTRAL_PIECE == Some(victim.piece) {
                return false;
            }
            if R::MOVE_EFFECTS.contains(&MoveEffect::Kiruke)
                && !Self::def(victim).royal
                && let Some((at, piece)) = self.rebirth(to, victim)
            {
                self.put_cell::<KEY>(at, Some(piece));
                captured = false;
            }
            if KEY && captured {
                self.effect_capture(victim, mover.color);
            }
        }
        self.put_cell::<KEY>(to, Some(mover));
        for effect in R::MOVE_EFFECTS {
            match effect {
                MoveEffect::Gravity => self.apply_gravity::<KEY>(),
                MoveEffect::Coin => {
                    if let Some((at, piece)) = coin
                        && !self.place_translated::<KEY>(at, from.unwrap(), to, piece)
                    {
                        return false;
                    }
                }
                MoveEffect::Epoxy => {
                    for &(at, piece) in &glued[..glued_count] {
                        if !self.place_translated::<KEY>(at, from.unwrap(), to, piece) {
                            return false;
                        }
                    }
                }
                MoveEffect::Kiruke => {}
                MoveEffect::Reversi => self.apply_reversi::<KEY>(to),
                MoveEffect::AntiKiruke if captured => {
                    if let Some(piece) = self.cells[to]
                        && let Some((at, _)) = self.rebirth(to, piece)
                    {
                        self.put_cell::<KEY>(to, None);
                        self.put_cell::<KEY>(at, Some(piece));
                    }
                }
                MoveEffect::Donden if from.is_some() => self.apply_donden::<KEY>(to),
                MoveEffect::Underwater => self.apply_underwater::<KEY>(from, to),
                MoveEffect::Nuclear => self.apply_nuclear::<KEY>(to),
                MoveEffect::Atomic if captured && !self.apply_atomic::<KEY>(to) => return false,
                _ => {}
            }
        }

        if self.cells[to].is_some() {
            match R::EFFECT_NIFU {
                EffectNifu::None => {}
                EffectNifu::Destination if !KEY && !self.classical_file_allowed(to) => {
                    return false;
                }
                EffectNifu::Whole
                    if !KEY && self.first_nifu(self.cells[to].unwrap().color).is_some() =>
                {
                    return false;
                }
                EffectNifu::Penalty if KEY => {
                    let loser = self.first_nifu(self.cells[to].unwrap().color);
                    R::set_effect_loser(&mut self.state, loser);
                }
                _ => {}
            }
        }
        self.side ^= 1;
        true
    }

    fn unchanged_pawn_file(&self, to: usize, mover: Cell) -> bool {
        // The standard pawn moves straight ahead. Drops were screened above.
        mover.piece != PAWN || self.pawns_in_file(mover.color, to / R::Geometry::HEIGHT) <= 1
    }

    fn pawns_in_file(&self, color: u8, file: usize) -> usize {
        self.pawns(color)
            .intersection(Self::effect_atoms().file_mask(file))
            .count() as usize
    }

    fn pawns(&self, color: u8) -> Bits<R> {
        self.kinds[PAWN.0 as usize * 2 + color as usize]
    }

    fn first_nifu(&self, color: u8) -> Option<u8> {
        // Core scans files in ascending order, preferring the landing piece's
        // side only when both sides violate the rule on the same file.
        let own = Self::first_duplicate_file(self.pawns(color));
        let other = Self::first_duplicate_file(self.pawns(color ^ 1));
        match (own, other) {
            (None, None) => None,
            (Some(own), Some(other)) if other < own => Some(color ^ 1),
            (Some(_), _) => Some(color),
            (None, Some(_)) => Some(color ^ 1),
        }
    }

    fn first_duplicate_file(mut pawns: Bits<R>) -> Option<usize> {
        let mut previous = R::Geometry::WIDTH;
        while let Some(at) = pawns.pop_first() {
            let file = at / R::Geometry::HEIGHT;
            if file == previous {
                return Some(file);
            }
            previous = file;
        }
        None
    }

    fn has_nifu(&self, scratch: &mut Scratch<R>) -> bool {
        *scratch
            .has_nifu
            .get_or_insert_with(|| self.first_nifu(self.side).is_some())
    }

    fn effect_capture(&mut self, victim: Cell, color: u8) {
        let id = R::captured_reserve(victim.piece, victim.color).unwrap();
        self.set_hand(color, id, self.hands.count(color, id) + 1);
    }

    fn translated(at: usize, from: usize, to: usize) -> Option<usize> {
        let (dx, dy) = Self::translation(from, to);
        R::Geometry::offset(at, dx, dy)
    }

    fn translation(from: usize, to: usize) -> (isize, isize) {
        let (x, y) = R::Geometry::coordinates(from).unwrap();
        let (u, v) = R::Geometry::coordinates(to).unwrap();
        (u as isize - x as isize, v as isize - y as isize)
    }

    fn place_translated<const KEY: bool>(
        &mut self,
        at: usize,
        from: usize,
        to: usize,
        piece: Cell,
    ) -> bool {
        let Some(dest) = Self::translated(at, from, to) else {
            return false;
        };
        if self.cells[dest].is_some() {
            return false;
        }
        self.put_cell::<KEY>(dest, Some(piece));
        true
    }

    pub(super) fn epoxied(&self, from: usize) -> Bits<R> {
        let mut group = Bits::<R>::EMPTY.with(from);
        let mut pending = group;
        while let Some(at) = pending.pop_first() {
            let color = self.cells[at].unwrap().color;
            let next = Self::effect_atoms()
                .orthogonal(at)
                .intersection(self.occupied[(color ^ 1) as usize])
                .intersection(group.complement());
            group = group.union(next);
            pending = pending.union(next);
        }
        group
    }

    fn epoxy_legal(
        &self,
        from: usize,
        to: usize,
        mover: Cell,
        group: Bits<R>,
        has_nifu: bool,
    ) -> bool {
        let mut attached = group.without(from);
        if attached == Bits::<R>::EMPTY && !has_nifu {
            // Only a standard pawn can affect nifu, and it moves straight.
            return true;
        }
        let stationary = group.complement();
        let occupied = self.all_occupied().intersection(stationary);
        let (dx, dy) = Self::translation(from, to);
        let pawns = [self.pawns(0), self.pawns(1)];
        let check_files = has_nifu
            || (dx != 0 && pawns[0].union(pawns[1]).intersection(group) != Bits::<R>::EMPTY);
        let mut projected = pawns.map(|squares| squares.intersection(stationary).without(to));
        if mover.piece == PAWN {
            projected[mover.color as usize].insert(to);
        }
        while let Some(at) = attached.pop_first() {
            let Some(dest) = R::Geometry::offset(at, dx, dy) else {
                return false;
            };
            // Translation is injective. Attached members cannot land on
            // one another or on the moving piece's destination.
            if occupied.contains(dest) {
                return false;
            }
            if check_files {
                for (color, mask) in pawns.iter().enumerate() {
                    if mask.contains(at) {
                        projected[color].insert(dest);
                    }
                }
            }
        }
        !check_files
            || projected
                .into_iter()
                .all(|pawns| Self::first_duplicate_file(pawns).is_none())
    }

    fn apply_gravity<const KEY: bool>(&mut self) {
        let occupied = self.all_occupied();
        let height = R::Geometry::HEIGHT;
        // A packed rank has no empty square immediately left of a piece.
        let mut gaps = occupied
            .shift_right(height)
            .intersection(occupied.complement());
        let mut visited_ranks = 0u16;
        while let Some(gap) = gaps.pop_first() {
            let rank = gap % height;
            let seen = 1 << rank;
            if visited_ranks & seen != 0 {
                continue;
            }
            visited_ranks |= seen;
            // The first gap next to a piece may be preceded by more empty cells.
            let mut dest = rank;
            while occupied.contains(dest) {
                dest += height;
            }
            for at in (gap + height..R::Geometry::SQUARES).step_by(height) {
                if occupied.contains(at) {
                    let piece = self.cells[at];
                    if KEY {
                        // Moving along a rank preserves material and advancement.
                        let atoms = Self::effect_atoms();
                        self.key ^= atoms.cell_key(at, piece) ^ atoms.cell_key(dest, piece);
                    }
                    self.put_cell::<false>(at, None);
                    self.put_cell::<false>(dest, piece);
                    dest += height;
                }
            }
        }
    }

    fn apply_reversi<const KEY: bool>(&mut self, to: usize) {
        let Some(mover) = self.cells[to] else { return };
        let friends = self.occupied[mover.color as usize];
        let enemies = self.occupied[(mover.color ^ 1) as usize];
        if R::NEUTRAL_PIECE.is_none()
            && Self::king_neighbors(to).intersection(enemies) == Bits::<R>::EMPTY
        {
            return;
        }
        for &(dx, dy) in KING {
            let mut ray = bracket::<R::Geometry>(to, dx, dy, friends, enemies, false);
            while let Some(square) = ray.pop_first() {
                let mut flipped = self.cells[square].unwrap();
                flipped.color = mover.color;
                self.put_cell::<KEY>(square, Some(flipped));
            }
        }
    }

    fn apply_donden<const KEY: bool>(&mut self, to: usize) {
        let Some(mut mover) = self.cells[to] else {
            return;
        };
        if let Some((at, mut other)) = self.donden_target(to, mover.color) {
            core::mem::swap(&mut mover.piece, &mut other.piece);
            self.put_cell::<KEY>(to, Some(mover));
            self.put_cell::<KEY>(at, Some(other));
        }
    }

    fn donden_target(&self, to: usize, color: u8) -> Option<(usize, Cell)> {
        let dy = if color == 0 { -1 } else { 1 };
        let at = R::Geometry::offset(to, 0, dy)?;
        let other = self.cells[at]?;
        (other.color != color).then_some((at, other))
    }

    fn apply_underwater<const KEY: bool>(&mut self, from: Option<usize>, to: usize) {
        let atoms = Self::effect_atoms();
        let occupied = self.all_occupied();
        let mut anchors = atoms.edge();
        let mut seeds = Bits::<R>::EMPTY.with(to);
        if let Some(from) = from {
            seeds = seeds.union(atoms.orthogonal(from));
        }
        seeds = seeds
            .intersection(occupied)
            .intersection(anchors.complement());
        while let Some(start) = seeds.pop_first() {
            let mut group = Bits::<R>::EMPTY.with(start);
            let mut pending = group;
            while let Some(at) = pending.pop_first() {
                let neighbors = atoms.orthogonal(at).intersection(occupied);
                if neighbors.intersection(anchors) != Bits::<R>::EMPTY {
                    // Every discovered square has a path to the edge, so
                    // later seeds can stop at any of these squares.
                    anchors = anchors.union(group);
                    break;
                }
                let next = neighbors.intersection(group.complement());
                group = group.union(next);
                pending = pending.union(next);
            }
            seeds = seeds.intersection(group.complement());
            // Removing a complete component cannot affect any other seed.
            if !anchors.contains(start) {
                while let Some(at) = group.pop_first() {
                    self.put_cell::<KEY>(at, None);
                }
            }
        }
    }

    fn apply_nuclear<const KEY: bool>(&mut self, to: usize) {
        let Some(mover) = self.cells[to] else { return };
        let mut enemies = Self::effect_atoms()
            .attacks(mover.piece, mover.color, to, self.all_occupied())
            .intersection(self.occupied[(mover.color ^ 1) as usize]);
        while let Some(at) = enemies.pop_first() {
            let mut piece = self.cells[at].unwrap();
            let id = Self::def(piece)
                .promotion
                .or_else(|| R::capture_return(piece.piece))
                .unwrap();
            if id != piece.piece {
                piece.piece = id;
                self.put_cell::<KEY>(at, Some(piece));
            }
        }
    }

    fn king_neighbors(to: usize) -> Bits<R> {
        Self::effect_atoms().attacks(KING_ID, 0, to, Bits::<R>::EMPTY)
    }

    fn atomic_allowed(&self, to: usize, mover: Cell) -> bool {
        !Self::def(mover).royal
            && Self::king_neighbors(to)
                .intersection(self.kinds[KING_ID.0 as usize * 2 + mover.color as usize])
                == Bits::<R>::EMPTY
    }

    fn apply_atomic<const KEY: bool>(&mut self, to: usize) -> bool {
        let Some(mover) = self.cells[to] else {
            return true;
        };
        if !self.atomic_allowed(to, mover) {
            return false;
        }
        self.put_cell::<KEY>(to, None);
        let mut around = Self::king_neighbors(to).intersection(self.all_occupied());
        while let Some(at) = around.pop_first() {
            let piece = self.cells[at].unwrap();
            if piece.piece != PAWN {
                self.put_cell::<KEY>(at, None);
                if KEY && piece.color != mover.color {
                    self.effect_capture(piece, mover.color);
                }
            }
        }
        true
    }

    fn rebirth(&self, to: usize, mut piece: Cell) -> Option<(usize, Cell)> {
        piece.piece = R::capture_return(piece.piece)?;
        let (file, _) = R::Geometry::coordinates(to).unwrap();
        let (files, rank) = home(piece.piece, piece.color);
        // Core considers only the nearest initial squares; if tied, it
        // considers them in ascending file order. All homes share a rank.
        let distance = files.iter().map(|&x| x.abs_diff(file)).min()?;
        files
            .iter()
            .filter(|&&x| x.abs_diff(file) == distance)
            .find_map(|&x| {
                let at = R::Geometry::index(x, rank).unwrap();
                self.cells[at].is_none().then_some((at, piece))
            })
    }
}

/// Standard shogi home squares (zero-based files and ranks).
pub(super) fn home(piece: PieceId, color: u8) -> (&'static [usize], usize) {
    let (files, rank): (&[usize], _) = match piece.0 {
        0 => (&[0, 1, 2, 3, 4, 5, 6, 7, 8], 6),
        1 => (&[0, 8], 8),
        2 => (&[1, 7], 8),
        3 => (&[2, 6], 8),
        4 => (if color == 0 { &[7] } else { &[1] }, 7),
        5 => (if color == 0 { &[1] } else { &[7] }, 7),
        6 => (&[3, 5], 8),
        7 => (&[4], 8),
        _ => (&[], 0),
    };
    (files, if color == 0 { rank } else { 8 - rank })
}

// An uninterrupted run of enemies between the landing square and a
// friendly piece (or an edge, in the edge-drop rule).
pub(super) fn bracket<G: BoardGeometry>(
    to: usize,
    dx: isize,
    dy: isize,
    friends: G::Bits,
    enemies: G::Bits,
    edge_captures: bool,
) -> G::Bits {
    let mut run = G::Bits::EMPTY;
    let mut at = to;
    while let Some(next) = G::offset(at, dx, dy) {
        if !enemies.contains(next) {
            return if friends.contains(next) { run } else { G::Bits::EMPTY };
        }
        run.insert(next);
        at = next;
    }
    if edge_captures { run } else { G::Bits::EMPTY }
}
