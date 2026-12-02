use super::*;

mod piece_moves;
pub use piece_moves::*;

#[cfg(test)]
#[cfg(not(feature = "variant-board"))]
mod tests;

// The private `commoner` module defines the private Commoner trait.
// This streamlines the implementation of move generation for all pieces apart from King.

mod commoner {
    use super::*;

    pub trait Commoner {
        const PIECE: Piece;

        fn pseudo_legals(color: Color, square: Square, blockers: BitBoard) -> BitBoard;
    }

    macro_rules! impl_moving_piece {
        ($square:ident,$color:ident,$blockers:ident; $($type:ident => $impl:expr),*) => {
            $(pub struct $type;

            impl Commoner for $type {
                const PIECE: Piece = Piece::$type;

                #[allow(unused_variables)]
                // allowing unused variables, since `blockers` is only used by sliders
                fn pseudo_legals($color: Color, $square: Square, $blockers: BitBoard) -> BitBoard {
                    $impl
                }
            })*
        };
    }

    impl_moving_piece! {
        square, color, blockers;
        Pawn => pawn_attacks(color, square),
        Lance => get_lance_moves(color, square, blockers),
        Knight => knight_attacks(color, square),
        Silver => silver_attacks(color, square),
        Gold => gold_attacks(color, square),
        Bishop => get_bishop_moves(color, square, blockers),
        Rook => get_rook_moves(color, square, blockers),
        Tokin => gold_attacks(color, square),
        PLance => gold_attacks(color, square),
        PSilver => gold_attacks(color, square),
        PKnight => gold_attacks(color, square),
        PBishop =>  get_bishop_moves(color, square, blockers) | gold_attacks(color, square),
        PRook => get_rook_moves(color, square, blockers) | silver_attacks(color, square)
    }
}

#[cfg(not(feature = "donor-category"))]
pub(super) fn native_piece_moves(
    piece: Piece,
    color: Color,
    from: Square,
    blockers: BitBoard,
) -> BitBoard {
    match piece {
        Piece::Pawn => pawn_attacks(color, from),
        Piece::Lance => get_lance_moves(color, from, blockers),
        Piece::Knight => knight_attacks(color, from),
        Piece::Silver => silver_attacks(color, from),
        Piece::Gold | Piece::Tokin | Piece::PLance | Piece::PKnight | Piece::PSilver => {
            gold_attacks(color, from)
        }
        Piece::Bishop => get_bishop_moves(color, from, blockers),
        Piece::Rook => get_rook_moves(color, from, blockers),
        Piece::PBishop => get_bishop_moves(color, from, blockers) | gold_attacks(color, from),
        Piece::PRook => get_rook_moves(color, from, blockers) | silver_attacks(color, from),
        Piece::King => king_attacks(color, from),
    }
}

macro_rules! abort_if {
    ($($expr:expr),*) => {
        $(if $expr {
            return true;
        })*
    }
}

impl Board {
    /// Generate physical moves without requiring the mover to evade check.
    /// Both capture-king profiles use this path, including donor variants.
    fn generate_capture_king_moves(
        &self,
        mask: BitBoard,
        board_moves: bool,
        drops: bool,
        mut listener: impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        if self.immediate_winner().is_some() {
            return false;
        }
        let color = self.side_to_move();
        if board_moves {
            for from in self.colors(color) & mask {
                let piece = self.piece_on(from).unwrap();
                #[cfg(feature = "donor-category")]
                let mut targets = crate::variant_rules::effective_movements(self, color, from)
                    .pseudo_legals(color, from, self.occupied());
                #[cfg(not(feature = "donor-category"))]
                let mut targets = native_piece_moves(piece, color, from, self.occupied());
                #[cfg(feature = "tenjiku-mate")]
                if piece == Piece::King {
                    targets = self.tenjiku_king_moves(color, from);
                }
                targets -= from.bitboard();
                if !cfg!(feature = "nakamaware") {
                    targets -= self.colors(color);
                }
                if piece == Piece::King {
                    targets &= self.king_destination_mask(color);
                }
                for to in targets {
                    for promotion in [false, true] {
                        if promotion
                            && (!piece.is_promotable()
                                || !(piece.can_promote(color, from)
                                    || piece.can_promote(color, to)))
                        {
                            continue;
                        }
                        if !promotion && piece.must_promote(color, to) {
                            continue;
                        }
                        // Moving a physical pawn must not leave a second native
                        // pawn on its file, even when a friendly pawn is captured.
                        if piece == Piece::Pawn && !promotion {
                            let remaining = self.colored_pieces(color, Piece::Pawn)
                                - from.bitboard()
                                - to.bitboard();
                            if !(remaining & to.file().bitboard()).is_empty() {
                                continue;
                            }
                        }
                        let mvs = PieceMoves::BoardMoves {
                            color,
                            piece,
                            from,
                            to: to.bitboard(),
                            prom_status: if promotion {
                                PromotionStatus::MustPromote
                            } else {
                                PromotionStatus::CannotPromote
                            },
                        };
                        if listener(mvs) {
                            return true;
                        }
                    }
                }
            }
        }
        if drops && !cfg!(feature = "fushiyo") {
            for piece in Piece::ALL.into_iter().take(Piece::HAND_NUM) {
                if !self.has_in_hand(color, piece) {
                    continue;
                }
                let mut to = !self.occupied() & !no_fly_zone(color, piece);
                if piece == Piece::Pawn {
                    to &= self.pawnless_files[color as usize];
                }
                if !to.is_empty() && listener(PieceMoves::Drops { color, piece, to }) {
                    return true;
                }
            }
        }
        false
    }

    #[inline(always)]
    fn king_destination_mask(&self, color: Color) -> BitBoard {
        let _ = color;
        #[cfg(feature = "igyoku")]
        {
            return BitBoard::EMPTY;
        }
        #[cfg(feature = "hitomasuou")]
        {
            return match color {
                Color::Black => {
                    Square::H4.bitboard()
                        | Square::H5.bitboard()
                        | Square::H6.bitboard()
                        | Square::I4.bitboard()
                        | Square::I5.bitboard()
                        | Square::I6.bitboard()
                }
                Color::White => {
                    Square::A4.bitboard()
                        | Square::A5.bitboard()
                        | Square::A6.bitboard()
                        | Square::B4.bitboard()
                        | Square::B5.bitboard()
                        | Square::B6.bitboard()
                }
            };
        }
        #[cfg(not(feature = "king-constraint-category"))]
        {
            BitBoard::FULL
        }
    }

    /// Piece placement after `mv`, plus the square and final piece it moved.
    ///
    /// Only piece placement affects attacks, so this applies just the square
    /// changes of `mv`; hands, pawn files, the move number, side to move and
    /// the cached checkers/pins are left as they were.
    #[cfg(any(feature = "donor-category", feature = "tenjiku-mate"))]
    fn variant_placement_after(&self, mv: Move) -> (Board, Square, Piece) {
        let color = self.side_to_move();
        let mut board = self.clone();
        match mv {
            Move::Drop { piece, to } => {
                board.inner.xor_square(piece, color, to);
                (board, to, piece)
            }
            Move::BoardMove {
                from,
                to,
                promotion,
            } => {
                let piece = self
                    .piece_on(from)
                    .expect("Missing piece on move's `from` square");
                if self.colors(!color).has(to) {
                    let capture = self.piece_on(to).unwrap();
                    board.inner.xor_square(capture, !color, to);
                }
                board.inner.xor_square(piece, color, from);
                let final_piece = if promotion { piece.promote() } else { piece };
                board.inner.xor_square(final_piece, color, to);
                (board, to, final_piece)
            }
        }
    }

    /// Whether `mv` leaves the mover's king unattacked. Pins are irrelevant
    /// here because the actual post-move placement is examined.
    #[cfg(feature = "donor-category")]
    fn variant_move_resolves_check(&self, mv: Move) -> bool {
        let (board, _, _) = self.variant_placement_after(mv);
        board
            .candidate_checkers(self.side_to_move(), BitBoard::EMPTY)
            .is_empty()
    }

    /// Whether `mv` checks the opponent's king, matching the checkers that
    /// `play_unchecked` would record (a pawn that has just made nifu is not
    /// counted as an attacker).
    #[cfg(feature = "donor-category")]
    fn variant_move_gives_check(&self, mv: Move) -> bool {
        let color = self.side_to_move();
        let (board, to, piece) = self.variant_placement_after(mv);
        let ignored_nifu_pawn = if piece == Piece::Pawn
            && (board.colored_pieces(color, Piece::Pawn) & to.file().bitboard()).len() > 1
        {
            to.bitboard()
        } else {
            BitBoard::EMPTY
        };
        !board
            .candidate_checkers(!color, ignored_nifu_pawn)
            .is_empty()
    }

    #[cfg(feature = "tenjiku-mate")]
    fn variant_move_resolves_check(&self, mv: Move) -> bool {
        let (board, _, _) = self.variant_placement_after(mv);
        board
            .calculate_checkers_and_pins(self.side_to_move())
            .0
            .is_empty()
    }

    #[cfg(feature = "tenjiku-mate")]
    fn variant_move_gives_check(&self, mv: Move) -> bool {
        let (board, _, _) = self.variant_placement_after(mv);
        !board
            .calculate_checkers_and_pins(!self.side_to_move())
            .0
            .is_empty()
    }

    /// Squares directly above/below an enemy piece.
    ///
    /// In the enemy-donor variants (taimen/haimen) a piece's effective movement is
    /// donated by the enemy piece one rank in front of / behind it. So moving one of
    /// our own pieces onto—or off of—such a square changes that enemy's effective
    /// movement, which can newly expose our king even when we are not in check.
    /// This is a cheap, direction-agnostic superset of the exact donor squares
    /// (the donor axis is purely vertical), so it never misses a relevant move.
    #[cfg(any(feature = "taimen", feature = "haimen"))]
    fn enemy_donor_axis(&self) -> BitBoard {
        let enemies = self.colors(!self.side_to_move());
        enemies.shift_north(1) | enemies.shift_south(1)
    }

    /// Whether a non-check move is safe for our king in an enemy-donor variant.
    ///
    /// Moves that neither place nor remove one of our pieces on the enemy donor
    /// axis cannot change any enemy's effective movement, so the ordinary pin/check
    /// filtering already applied is exact. Moves that do touch the donor axis need a
    /// full post-move recheck because they can grant an adjacent enemy new movement.
    #[cfg(any(feature = "taimen", feature = "haimen"))]
    fn enemy_donor_move_safe(&self, mv: Move, donor_axis: BitBoard) -> bool {
        let touches_axis = match mv {
            Move::BoardMove { from, to, .. } => donor_axis.has(from) || donor_axis.has(to),
            Move::Drop { to, .. } => donor_axis.has(to),
        };
        !touches_axis || self.variant_move_resolves_check(mv)
    }

    /// Enemy pieces that currently donate movement to another enemy piece in a
    /// same-side donor variant. Capturing one of these pieces can change the
    /// recipient's effective movement and create a new attack on our King.
    #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
    fn opposing_same_side_donors(&self) -> BitBoard {
        use crate::variant_rules::{MovementInfluence, influencing_donor_squares};

        let enemy = !self.side_to_move();
        let influence = MovementInfluence::compute(self, enemy);
        let mut donors = BitBoard::EMPTY;
        for recipient in influence.has_influence {
            donors |= influencing_donor_squares(self, enemy, recipient);
        }
        donors
    }

    /// Recheck captures that remove an opponent's active same-side donor.
    #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
    fn same_side_donor_capture_safe(&self, mv: Move) -> bool {
        let Move::BoardMove { to, .. } = mv else {
            return true;
        };
        if !self.colors(!self.side_to_move()).has(to) {
            return true;
        }
        !self.opposing_same_side_donors().has(to) || self.variant_move_resolves_check(mv)
    }

    /// Generate not-in-check board moves for same-side donor variants, replaying
    /// only captures that remove an active opposing donor. Other moves retain the
    /// batched fast path.
    #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
    fn generate_same_side_donor_safe_board<F: FnMut(PieceMoves) -> bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        debug_assert!(self.checkers.is_empty());
        let stm = self.side_to_move();
        let enemies = self.colors(!stm);
        let mut donors = None;
        let mut filter = |mvs: PieceMoves| {
            let PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to,
                prom_status,
            } = mvs
            else {
                return listener(mvs);
            };
            let captures = to & enemies;
            let needs_recheck = if captures.is_empty() {
                BitBoard::EMPTY
            } else {
                captures & *donors.get_or_insert_with(|| self.opposing_same_side_donors())
            };
            let safe = to & !needs_recheck;
            if !safe.is_empty()
                && listener(PieceMoves::BoardMoves {
                    color,
                    piece,
                    from,
                    to: safe,
                    prom_status,
                })
            {
                return true;
            }
            if needs_recheck.is_empty() {
                return false;
            }
            let recheck = PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to: needs_recheck,
                prom_status,
            };
            for mv in recheck {
                if self.variant_move_resolves_check(mv)
                    && listener(Self::variant_singleton_piece_moves(mv, stm, piece))
                {
                    return true;
                }
            }
            false
        };
        self.add_all_legals::<_, false>(mask, &mut filter)
    }

    /// Generate not-in-check board moves for enemy-donor variants, rechecking the
    /// post-move king safety of any move that can change an enemy's donated movement.
    ///
    /// Moves that touch neither end of the donor axis cannot change an enemy's
    /// effective movement, so the whole batch is forwarded unchanged (cheap path).
    /// Only the destinations that can change a donor are split out and rechecked
    /// individually with a post-move recompute.
    #[cfg(any(feature = "taimen", feature = "haimen"))]
    fn generate_enemy_donor_safe_board<F: FnMut(PieceMoves) -> bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        debug_assert!(self.checkers.is_empty());
        let donor_axis = self.enemy_donor_axis();
        let stm = self.side_to_move();
        let mut filter = |mvs: PieceMoves| {
            let PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to,
                prom_status,
            } = mvs
            else {
                // `add_all_legals` only emits board moves; forward anything else.
                return listener(mvs);
            };
            // Moving off the donor axis changes a donor regardless of destination;
            // otherwise only destinations on the donor axis can change one.
            let needs_recheck = if donor_axis.has(from) {
                to
            } else {
                to & donor_axis
            };
            let safe = to & !needs_recheck;
            if !safe.is_empty()
                && listener(PieceMoves::BoardMoves {
                    color,
                    piece,
                    from,
                    to: safe,
                    prom_status,
                })
            {
                return true;
            }
            if needs_recheck.is_empty() {
                return false;
            }
            let recheck = PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to: needs_recheck,
                prom_status,
            };
            for mv in recheck {
                if self.variant_move_resolves_check(mv)
                    && listener(Self::variant_singleton_piece_moves(mv, stm, piece))
                {
                    return true;
                }
            }
            false
        };
        self.add_all_legals::<_, false>(mask, &mut filter)
    }

    /// Generate not-in-check drops for enemy-donor variants, rechecking post-move
    /// king safety of any drop that can grant an adjacent enemy new movement.
    ///
    /// Drops onto squares off the donor axis are forwarded as a batch; only drops
    /// onto the donor axis are split out and rechecked individually.
    #[cfg(any(feature = "taimen", feature = "haimen"))]
    fn generate_enemy_donor_safe_drops<F: FnMut(PieceMoves) -> bool>(
        &self,
        piece_filter: Option<Piece>,
        listener: &mut F,
    ) -> bool {
        debug_assert!(self.checkers.is_empty());
        let donor_axis = self.enemy_donor_axis();
        let stm = self.side_to_move();
        let targets = !self.occupied();
        let mut filter = |mvs: PieceMoves| {
            let PieceMoves::Drops { color, piece, to } = mvs else {
                return listener(mvs);
            };
            if piece_filter.is_some_and(|wanted| wanted != piece) {
                return false;
            }
            let needs_recheck = to & donor_axis;
            let safe = to & !needs_recheck;
            if !safe.is_empty()
                && listener(PieceMoves::Drops {
                    color,
                    piece,
                    to: safe,
                })
            {
                return true;
            }
            if needs_recheck.is_empty() {
                return false;
            }
            let recheck = PieceMoves::Drops {
                color,
                piece,
                to: needs_recheck,
            };
            for mv in recheck {
                if self.variant_move_resolves_check(mv)
                    && listener(Self::variant_singleton_piece_moves(mv, stm, piece))
                {
                    return true;
                }
            }
            false
        };
        self.add_all_drops::<_, false>(&mut filter, targets)
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    ))]
    fn variant_singleton_piece_moves(mv: Move, color: Color, piece: Piece) -> PieceMoves {
        match mv {
            Move::BoardMove {
                from,
                to,
                promotion,
            } => PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to: to.bitboard(),
                prom_status: if promotion {
                    PromotionStatus::MustPromote
                } else {
                    PromotionStatus::CannotPromote
                },
            },
            Move::Drop { piece, to } => PieceMoves::Drops {
                color,
                piece,
                to: to.bitboard(),
            },
        }
    }

    /// Pins that make replaying unnecessary for moves that keep every enemy
    /// effective movement, for a side that has a king and is not in check.
    ///
    /// When not in check and the enemy's effective movements stay the same,
    /// only lifting a sole blocker off a ray can expose the king, which is
    /// exactly what a pin describes.
    #[cfg(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn no_pin_rule_pins(&self) -> BitBoard {
        debug_assert!(self.checkers.is_empty());
        self.candidate_pins(self.side_to_move(), BitBoard::EMPTY)
    }

    /// Whether `mv` (not a capture) leaves every enemy effective movement as
    /// it is.
    ///
    /// Anki and Tenjiku donors, and Neko/Yokoneko runs, consist of the
    /// enemy's own pieces, so only a capture changes them. Nekoneko and
    /// Yokonekoneko runs also contain our pieces, so neither the run a piece
    /// leaves nor the run it joins may hold an enemy. A Tenkyo enemy borrows from
    /// the point-symmetric square, which must not be one we change.
    #[cfg(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn keeps_enemy_movements(&self, mv: Move) -> bool {
        let enemies = self.colors(!self.side_to_move());
        let (changed, to) = match mv {
            Move::BoardMove { from, to, .. } => (from.bitboard() | to.bitboard(), to),
            Move::Drop { to, .. } => (to.bitboard(), to),
        };
        if enemies.has(to) {
            return false;
        }
        #[cfg(any(feature = "nekoneko", feature = "yokonekoneko"))]
        let affected = {
            use crate::variant_rules::neko::run_squares;
            // Only the run the piece leaves and the run it joins change.
            let occupied = self.occupied();
            let after = (occupied & !changed) | to.bitboard();
            match mv {
                Move::BoardMove { from, .. } => {
                    run_squares(occupied, from) | run_squares(after, to)
                }
                Move::Drop { .. } => run_squares(after, to),
            }
        };
        #[cfg(feature = "tenkyo")]
        let affected = changed
            .into_iter()
            .fold(BitBoard::EMPTY, |bb, sq| bb | sq.flip().bitboard());
        #[cfg(not(any(feature = "nekoneko", feature = "yokonekoneko", feature = "tenkyo")))]
        let affected = {
            let _ = changed;
            BitBoard::EMPTY
        };
        (affected & enemies).is_empty()
    }

    /// Expands `mvs` into individual moves and forwards to `listener` only those
    /// that leave our own king safe on the actual post-move position.
    ///
    /// In these variants a move can change the enemy's effective movements
    /// (a capture removes a donor; Nekoneko/Yokonekoneko runs and Tenkyo
    /// mirrors include our own pieces), so evasion masks and pins alone cannot
    /// decide legality. Moves that keep every enemy movement while we are not
    /// in check are decided by pins (`pins` caches them for one generation);
    /// all other moves are replayed and our king is re-examined.
    /// In Tenjiku Shogi, giving check can grant the enemy King a new attack.
    #[cfg(any(
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    ))]
    fn emit_king_safe_moves<F: FnMut(PieceMoves) -> bool>(
        &self,
        mvs: PieceMoves,
        #[cfg(feature = "donor-category")] pins: &mut Option<BitBoard>,
        listener: &mut F,
    ) -> bool {
        #[cfg(feature = "donor-category")]
        let color = self.side_to_move();
        #[cfg(feature = "donor-category")]
        let fast_path = self.checkers.is_empty() && self.has(color, Piece::King);
        for mv in mvs {
            #[cfg(feature = "donor-category")]
            let clean = fast_path
                && !matches!(mv, Move::BoardMove { from, .. } if from == self.king(color))
                && self.keeps_enemy_movements(mv);
            #[cfg(feature = "donor-category")]
            let legal = match (clean, mv) {
                (true, Move::BoardMove { from, to, .. }) => {
                    // Pins are computed once per generation, on first use.
                    let pinned = *pins.get_or_insert_with(|| self.no_pin_rule_pins());
                    !pinned.has(from) || line_ray(self.king(color), from).has(to)
                }
                (true, Move::Drop { .. }) => true,
                _ => self.variant_move_resolves_check(mv),
            };
            #[cfg(feature = "tenjiku-mate")]
            let legal = self.variant_move_resolves_check(mv);
            if legal {
                let piece = match mv {
                    Move::BoardMove { from, .. } => self.piece_on(from).unwrap(),
                    Move::Drop { piece, .. } => piece,
                };
                let singleton = Self::variant_singleton_piece_moves(mv, self.side_to_move(), piece);
                if listener(singleton) {
                    return true;
                }
            }
        }
        false
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    ))]
    fn generate_variant_evasions<F: FnMut(PieceMoves) -> bool>(&self, listener: &mut F) -> bool {
        debug_assert!(!self.checkers.is_empty());

        let mut filter = |mvs: PieceMoves| {
            for mv in mvs {
                if self.variant_move_resolves_check(mv) {
                    let singleton = match mv {
                        Move::BoardMove { from, .. } => Self::variant_singleton_piece_moves(
                            mv,
                            self.side_to_move(),
                            self.piece_on(from).unwrap(),
                        ),
                        Move::Drop { piece, .. } => {
                            Self::variant_singleton_piece_moves(mv, self.side_to_move(), piece)
                        }
                    };
                    if listener(singleton) {
                        return true;
                    }
                }
            }
            false
        };

        // In the enemy-donor variants a single check can also be resolved by
        // changing the checker's donated movement — occupying its donor square, or
        // moving its current donor away — and those squares lie outside the usual
        // interpose/capture set. Generate the full move set (as the double-check
        // case already does) and let the post-move filter decide. Same-side variants
        // keep the cheaper between-rays/donor-capture targets.
        #[cfg(any(feature = "taimen", feature = "haimen"))]
        abort_if! {
            self.add_all_drops::<_, false>(&mut filter, !self.occupied()),
            self.add_all_legals::<_, false>(BitBoard::FULL, &mut filter)
        }

        #[cfg(not(any(feature = "taimen", feature = "haimen")))]
        if self.checkers.len() == 1 {
            abort_if! {
                self.add_all_drops::<_, true>(&mut filter, self.target_drops::<true>()),
                self.add_all_legals::<_, true>(BitBoard::FULL, &mut filter)
            }
        } else {
            abort_if!(self.add_all_legals::<_, false>(BitBoard::FULL, &mut filter));
        }
        false
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    ))]
    fn generate_variant_board_evasions<F: FnMut(PieceMoves) -> bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        debug_assert!(!self.checkers.is_empty());

        let mut filter = |mvs: PieceMoves| {
            for mv in mvs {
                if self.variant_move_resolves_check(mv) {
                    if let Move::BoardMove { from, .. } = mv {
                        let singleton = Self::variant_singleton_piece_moves(
                            mv,
                            self.side_to_move(),
                            self.piece_on(from).unwrap(),
                        );
                        if listener(singleton) {
                            return true;
                        }
                    }
                }
            }
            false
        };

        // Enemy-donor variants generate the full board-move set so donor-changing
        // evasions outside the interpose/capture squares are considered.
        #[cfg(any(feature = "taimen", feature = "haimen"))]
        return self.add_all_legals::<_, false>(mask, &mut filter);

        #[cfg(not(any(feature = "taimen", feature = "haimen")))]
        if self.checkers.len() == 1 {
            self.add_all_legals::<_, true>(mask, &mut filter)
        } else {
            self.add_all_legals::<_, false>(mask, &mut filter)
        }
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen"
    ))]
    fn generate_variant_drop_evasions<F: FnMut(PieceMoves) -> bool>(
        &self,
        listener: &mut F,
        piece_filter: Option<Piece>,
    ) -> bool {
        debug_assert!(!self.checkers.is_empty());

        let mut filter = |mvs: PieceMoves| {
            for mv in mvs {
                if self.variant_move_resolves_check(mv) {
                    if let Move::Drop { piece, .. } = mv {
                        if piece_filter.is_none_or(|filter| filter == piece) {
                            let singleton =
                                Self::variant_singleton_piece_moves(mv, self.side_to_move(), piece);
                            if listener(singleton) {
                                return true;
                            }
                        }
                    }
                }
            }
            false
        };

        // Enemy-donor variants can resolve check (even a double check) by dropping a
        // piece onto the checker's donor square, which lies outside the interpose
        // squares, so generate drops onto every empty square and let the filter decide.
        #[cfg(any(feature = "taimen", feature = "haimen"))]
        return self.add_all_drops::<_, false>(&mut filter, !self.occupied());

        #[cfg(not(any(feature = "taimen", feature = "haimen")))]
        if self.checkers.len() == 1 {
            let targets = self.target_drops::<true>();
            self.add_all_drops::<_, true>(&mut filter, targets)
        } else {
            false
        }
    }

    // Target destination squares of board moves (other than by King).
    //
    // This function is only called when there is _at most one_ checker.
    // Its main purpose is to reduce the number of target squares when the
    // King is in check (and to prevent illegal capture of one's own pieces
    // ...which actually sometimes is observed in amateur tournaments...).
    //
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    fn target_squares<const IN_CHECK: bool>(&self) -> BitBoard {
        let color = self.side_to_move();
        let targets = if IN_CHECK {
            // when in check, we must block the checker or capture it
            // (or the King must run, but this function is not used for King moves)
            debug_assert!(self.checkers.len() == 1);
            let checker = self.checkers.next_square().unwrap();
            let our_king = self.king(color);
            get_between_rays(checker, our_king) | checker.bitboard()
        } else {
            BitBoard::FULL
        };
        targets & !self.colors(color)
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn target_squares<const IN_CHECK: bool>(&self) -> BitBoard {
        #[cfg(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ))]
        {
            // In neko run-reflection variants, capturing, relocating, or dropping
            // any piece can re-segment a run and change a checker's effective
            // movement. We therefore do not narrow evasion destinations here and
            // rely on `variant_move_resolves_check` to filter the candidates.
            let _ = IN_CHECK;
            let color = self.side_to_move();
            BitBoard::FULL & !self.colors(color)
        }
        #[cfg(not(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )))]
        {
            let color = self.side_to_move();
            let targets = if IN_CHECK {
                debug_assert!(self.checkers.len() == 1);
                let checker = self.checkers.next_square().unwrap();
                let our_king = self.king(color);
                let mut targets = get_between_rays(checker, our_king) | checker.bitboard();

                let them = !color;
                #[cfg(any(
                    feature = "annan",
                    feature = "anhoku",
                    feature = "taimen",
                    feature = "haimen"
                ))]
                {
                    // In single-donor variants, capturing the donor may resolve
                    // check only if the checker does not also attack natively.
                    let donors =
                        crate::variant_rules::influencing_donor_squares(self, them, checker);
                    if !donors.is_empty() {
                        let native_piece = self.piece_on(checker).unwrap();
                        let native_attacks = crate::variant_rules::pseudo_legals_for(
                            native_piece,
                            them,
                            checker,
                            self.occupied(),
                        );
                        if !native_attacks.has(our_king) {
                            targets |= donors;
                        }
                    }
                }
                #[cfg(feature = "antouzai")]
                {
                    // With multiple donors, any donor capture can potentially
                    // remove one part of a union attack, so let the final legality
                    // check decide.
                    targets |= crate::variant_rules::influencing_donor_squares(self, them, checker);
                }
                targets
            } else {
                BitBoard::FULL
            };
            targets & !self.colors(color)
        }
    }

    // Similar to target_squares but for drop moves.
    //
    // In check, a drop can only be used to interpose. Otherwise, any empty square is ok.
    // Note that this doesn't exclude the forbidden drop ranks of Pawn, Lance and Knight.
    //
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    fn target_drops<const IN_CHECK: bool>(&self) -> BitBoard {
        let color = self.side_to_move();
        let open_squares = !self.occupied();

        if IN_CHECK {
            // when in check, we must block the checker
            let checkers = self.checkers & self.sliders(!color);
            if !checkers.is_empty() {
                debug_assert!(checkers.len() == 1);
                let checker = self.checkers.next_square().unwrap();
                let our_king = self.king(color);
                get_between_rays(checker, our_king) & open_squares
            } else {
                // check is not by a sliding piece, all drops are illegal!
                BitBoard::EMPTY
            }
        } else {
            open_squares
        }
    }

    // Enemy-donor variants (taimen/haimen) generate all drops while in check and
    // rely on the post-move filter, so they never restrict drop targets here.
    #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
    fn target_drops<const IN_CHECK: bool>(&self) -> BitBoard {
        let color = self.side_to_move();
        let open_squares = !self.occupied();

        if IN_CHECK {
            debug_assert!(self.checkers.len() == 1);
            let checker = self.checkers.next_square().unwrap();
            let them = !color;
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen"
            ))]
            let is_slider_check = crate::variant_rules::is_slider_movement(
                crate::variant_rules::effective_piece(self, them, checker),
            );
            #[cfg(feature = "antouzai")]
            let is_slider_check =
                crate::variant_rules::effective_movements(self, them, checker).has_slider();
            if is_slider_check {
                let our_king = self.king(color);
                get_between_rays(checker, our_king) & open_squares
            } else {
                // Non-slider check — no interposition possible via drops
                BitBoard::EMPTY
            }
        } else {
            open_squares
        }
    }

    fn emit_board_moves<F: FnMut(PieceMoves) -> bool>(
        &self,
        color: Color,
        piece: Piece,
        from: Square,
        to: BitBoard,
        prom_status: PromotionStatus,
        listener: &mut F,
    ) -> bool {
        if to.is_empty() {
            return false;
        }

        #[cfg(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ))]
        if piece == Piece::Pawn {
            return self.emit_variant_pawn_moves(color, from, to, listener);
        }

        listener(PieceMoves::BoardMoves {
            color,
            piece,
            from,
            to,
            prom_status,
        })
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn emit_variant_pawn_moves<F: FnMut(PieceMoves) -> bool>(
        &self,
        color: Color,
        from: Square,
        to: BitBoard,
        listener: &mut F,
    ) -> bool {
        let zone = prom_zone(color);
        let can_promote_from = zone.has(from);
        let mut standard = to;
        let mut promo_only = BitBoard::EMPTY;

        for square in to {
            if self.pawn_move_would_be_nifu(color, from, square, false) {
                standard ^= square.bitboard();
                if can_promote_from || zone.has(square) {
                    promo_only |= square.bitboard();
                }
            }
        }

        abort_if! {
            !standard.is_empty() && listener(PieceMoves::BoardMoves {
                color,
                piece: Piece::Pawn,
                from,
                to: standard,
                prom_status: PromotionStatus::Undecided,
            }),
            !promo_only.is_empty() && listener(PieceMoves::BoardMoves {
                color,
                piece: Piece::Pawn,
                from,
                to: promo_only,
                prom_status: PromotionStatus::MustPromote,
            })
        }
        false
    }

    // Board moves

    /// Pins that may be used as a hard pre-move filter.
    ///
    /// In the enemy-donor variants (taimen/haimen) a pin can be a *false* pin: the
    /// blocker (or another of our pieces on the donor axis) may be what makes the
    /// pinning enemy a slider, so moving it dissolves the pin instead of exposing
    /// the king. Such pieces are excluded here and revalidated by the post-move
    /// replay (`variant_move_resolves_check`) instead. A piece off the donor axis
    /// cannot change any enemy's effective movement, so its pin is always genuine.
    #[inline]
    fn effective_pinned(&self) -> BitBoard {
        #[cfg(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ))]
        {
            BitBoard::EMPTY
        }
        #[cfg(all(
            not(any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            )),
            any(feature = "taimen", feature = "haimen")
        ))]
        {
            self.pinned & !self.enemy_donor_axis()
        }
        #[cfg(not(any(
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )))]
        {
            self.pinned
        }
    }

    // Generate legal moves for all the "commoners" (all pieces except King).
    // `mask` is used to select from-squares
    fn add_common_legals<
        P: commoner::Commoner,
        F: FnMut(PieceMoves) -> bool,
        const IN_CHECK: bool,
    >(
        &self,
        mask: BitBoard,
        prom_status: PromotionStatus,
        listener: &mut F,
    ) -> bool {
        let target_squares = self.target_squares::<IN_CHECK>();

        if IN_CHECK && target_squares.is_empty() {
            return false;
        }

        let color = self.side_to_move();
        let pieces = self.colored_pieces(color, P::PIECE) & mask;
        let pinned = self.effective_pinned();
        let blockers = self.occupied();

        for from in pieces & !pinned {
            let to = P::pseudo_legals(color, from, blockers) & target_squares;
            abort_if!(self.emit_board_moves(color, P::PIECE, from, to, prom_status, listener));
        }

        if !IN_CHECK && P::PIECE != Piece::Knight && self.has(color, Piece::King) {
            // Pinned pieces (apart from Knight!) can still move along the attack ray between King and checker.
            // Only consider pinned pieces when not in check, since a pinned piece can never capture a checker.
            let our_king = self.king(color);
            for from in pieces & pinned {
                let to = P::pseudo_legals(color, from, blockers)
                    & line_ray(our_king, from)
                    & target_squares;

                abort_if!(self.emit_board_moves(color, P::PIECE, from, to, prom_status, listener));
            }
        }
        false
    }

    #[allow(dead_code)]
    fn add_goldlike_legals<F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        let target_squares = self.target_squares::<IN_CHECK>();

        if IN_CHECK && target_squares.is_empty() {
            return false;
        }

        let color = self.side_to_move();
        let pieces = self.pseudo_tokins() & self.colors(color) & mask;
        let pinned = self.pinned;

        for from in pieces & !pinned {
            // Only goldlike pieces that are not pinned
            let to = gold_attacks(color, from) & target_squares;
            if !to.is_empty() {
                let piece = self.piece_on(from).unwrap();
                abort_if!(listener(PieceMoves::BoardMoves {
                    color,
                    piece,
                    from,
                    to,
                    prom_status: PromotionStatus::CannotPromote,
                }));
            }
        }

        if !IN_CHECK && self.has(color, Piece::King) {
            // Pinned gold-like pieces can still move along the attack ray between King and checker.
            // Only consider pinned pieces when not in check, since a pinned piece can never capture a checker!
            let our_king = self.king(color);
            for from in pieces & pinned {
                let to = gold_attacks(color, from) & line_ray(our_king, from) & target_squares;

                if !to.is_empty() {
                    let piece = self.piece_on(from).unwrap();
                    assert!((to & self.colors(color)).is_empty());
                    abort_if!(listener(PieceMoves::BoardMoves {
                        color,
                        piece,
                        from,
                        to,
                        prom_status: PromotionStatus::CannotPromote,
                    }));
                }
            }
        }
        false
    }

    // Is the King (of the side-to-move) safe on this square?
    //
    // This function seems inefficient since it recomputes the opponent's attacks.
    // But all those attacks have been computed on the preceding move, so if they
    // were cached this function could perhaps be optimized.
    // But there are two problems: (1) Move generation (generation of attacks) is
    // lazy. It can be interrupted by a listener, so that we don't generate all
    // possible moves. (2) Even if all moves (and attacks) are generated, those
    // become partially invalidated by actually making a move. Playing a move
    // invalidates the attacks of the moving piece and may either block sliders
    // or open up slider rays. So, it's not at all trivial to determine King
    // safety by efficient caching since this would require more work in
    // maintaining some cached data struct of 'attacks'. However...

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    #[inline]
    fn king_safe_on(&self, square: Square) -> bool {
        macro_rules! lazy_and {
            ($lhs:expr, $rhs:expr) => {
                if $lhs.0 == 0 {
                    BitBoard::EMPTY
                } else {
                    $lhs & $rhs
                }
            };
        }

        macro_rules! short_circuit {
            ($($attackers:expr),*) => {
                $(if !$attackers.is_empty() {
                    return false;
                })*
                true
            }
        }

        let color = self.side_to_move();
        let their_pieces = self.colors(!color);
        let kings = self.pieces(Piece::King);

        // simulate moving the King to the square (for slider attack generation)
        let blockers =
            (self.occupied() ^ self.colored_pieces(color, Piece::King)) | square.bitboard();

        // testing the sliders takes up about half of the test time;
        // using lazy_and improves throughput by about 17%
        short_circuit! {
            gold_attacks(color, square) & their_pieces & (self.pseudo_golds() | kings),
            silver_attacks(color, square) & their_pieces & (self.pseudo_silvers() | kings),
            knight_attacks(color, square) & their_pieces & self.pieces(Piece::Knight),
            pawn_attacks(color, square) & their_pieces & self.pieces(Piece::Pawn),
            lazy_and! {
                // by first filtering on pseudo attacks, this whole function becomes almost twice as fast
                bishop_pseudo_attacks(square) & (self.pieces(Piece::Bishop) | self.pieces(Piece::PBishop)) & their_pieces,
                get_bishop_moves(color, square, blockers)
            },
            lazy_and! {
                rook_pseudo_attacks(square) & (self.pieces(Piece::Rook) | self.pieces(Piece::PRook)) & their_pieces,
                get_rook_moves(color, square, blockers)
            },
            lazy_and! {
                lance_pseudo_attacks(color, square) & self.pieces(Piece::Lance) & their_pieces,
                get_lance_moves(color, square, blockers)
            }
        }
    }

    /// Variant-aware king safety check.
    ///
    /// Checks if any opponent piece (using its effective movement) can
    /// attack the given square.
    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn variant_king_safe_on(&self, square: Square) -> bool {
        // In influence variants, captures can change the opponent's donor graph,
        // so king safety must be evaluated on the actual post-move position.
        self.variant_move_resolves_check(Move::BoardMove {
            from: self.king(self.side_to_move()),
            to: square,
            promotion: false,
        })
    }

    fn is_illegal_mate_by_pawn_drop(&self, to: Square) -> bool {
        let them = !self.side_to_move();
        if !self.has(them, Piece::King) {
            return false;
        }
        // Uchi-fuzume needs the dropped pawn to give check. In piece-influence
        // variants the pawn may borrow any movement, so test that movement on
        // the post-drop placement before replaying the whole drop.
        #[cfg(feature = "donor-category")]
        if !self.dropped_pawn_gives_check(to) {
            return false;
        }
        if cfg!(feature = "tenjiku-mate")
            && !pawn_attacks(self.side_to_move(), to).has(self.king(them))
        {
            return false;
        }
        let mut board = self.clone();
        board.play_unchecked(Move::Drop {
            piece: Piece::Pawn,
            to,
        });

        // Uchi-fuzume only applies when the dropped pawn itself gives check.
        if !board.checkers.has(to) {
            return false;
        }

        // Capturing the pawn is the usual evasion; finding one legal capture
        // settles the question without enumerating every evasion.
        #[cfg(feature = "donor-category")]
        if board.has_legal_capture_of(to) {
            return false;
        }

        // An unsafe pawn drop cannot be an evasion. Avoid recursive mate
        // tests on counterchecks that leave the dropping side in check.
        if cfg!(feature = "tenjiku-mate") && !board.calculate_checkers_and_pins(!them).0.is_empty()
        {
            return false;
        }

        // Uchi-fuzume depends on actual evasions, even if an outcome rule
        // such as Oute has already ended play in the checking position.
        let has_legal_moves = board.generate_drops_without_outcome(|_| true)
            || board.generate_board_moves_for_without_outcome(BitBoard::FULL, |_| true);

        !has_legal_moves
    }

    /// Whether a pawn dropped on `to` attacks the opponent's king with its
    /// effective movement.
    #[cfg(feature = "donor-category")]
    fn dropped_pawn_gives_check(&self, to: Square) -> bool {
        let color = self.side_to_move();
        let their_king = self.king(!color);
        let occupied = self.occupied();
        // Only the first square on a ray from the king, or a knight square,
        // can attack it.
        let reachable = get_rook_moves(!color, their_king, occupied)
            | get_bishop_moves(!color, their_king, occupied)
            | knight_attacks(!color, their_king);
        if !reachable.has(to) {
            return false;
        }
        let (board, _, _) = self.variant_placement_after(Move::Drop {
            piece: Piece::Pawn,
            to,
        });
        crate::variant_rules::effective_movements(&board, color, to)
            .pseudo_legals(color, to, occupied | to.bitboard())
            .has(their_king)
    }

    /// Whether the side to move has a legal move capturing the piece on
    /// `target`. A `false` answer only means no capture was found.
    #[cfg(feature = "donor-category")]
    fn has_legal_capture_of(&self, target: Square) -> bool {
        let color = self.side_to_move();
        let occupied = self.occupied();
        // A capturer sits on the first square of a ray from `target` or on a
        // knight square, as with checkers.
        let capturers = (get_rook_moves(color, target, occupied)
            | get_bishop_moves(color, target, occupied)
            | knight_attacks(!color, target))
            & self.colors(color);
        capturers.into_iter().any(|from| {
            crate::variant_rules::effective_movements(self, color, from)
                .pseudo_legals(color, from, occupied)
                .has(target)
                && [false, true].into_iter().any(|promotion| {
                    self.is_legal_board_move(Move::BoardMove {
                        from,
                        to: target,
                        promotion,
                    })
                })
        })
    }

    fn filter_illegal_pawn_drop_mates(&self, mut to: BitBoard) -> BitBoard {
        let mut illegal = BitBoard::EMPTY;
        for square in to {
            if self.is_illegal_mate_by_pawn_drop(square) {
                illegal |= square.bitboard();
            }
        }
        to &= !illegal;
        to
    }

    fn add_king_legals<F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        let color = self.side_to_move();
        if !self.has(color, Piece::King) {
            return false;
        }

        let our_pieces = self.colors(color);
        let our_king = self.king(color);
        if !mask.has(our_king) {
            return false;
        }

        #[cfg(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ))]
        let mut moves = {
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo"
            ))]
            {
                let eff = crate::variant_rules::effective_piece(self, color, our_king);
                crate::variant_rules::pseudo_legals_for(eff, color, our_king, self.occupied())
                    & !our_pieces
            }
            #[cfg(any(feature = "antouzai", feature = "tenjiku", feature = "anki"))]
            {
                crate::variant_rules::effective_movements(self, color, our_king).pseudo_legals(
                    color,
                    our_king,
                    self.occupied(),
                ) & !our_pieces
            }
        };

        #[cfg(not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )))]
        let mut moves = king_attacks(color, our_king) & !our_pieces;

        #[cfg(feature = "tenjiku-mate")]
        let mut moves = self.tenjiku_king_moves(color, our_king) & !our_pieces;

        moves &= self.king_destination_mask(color);

        #[cfg(not(feature = "tenjiku-mate"))]
        for to in moves {
            // removing unsafe squares should generally be more efficient than
            // adding safe squares since (until the endgame) most squares are safe
            #[cfg(not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            )))]
            let safe = self.king_safe_on(to);
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            ))]
            let safe = self.variant_king_safe_on(to);

            if !safe {
                moves ^= to.bitboard();
            }
        }
        if !moves.is_empty() {
            abort_if!(listener(PieceMoves::BoardMoves {
                color,
                piece: Piece::King,
                from: our_king,
                to: moves,
                prom_status: PromotionStatus::CannotPromote,
            }));
        }
        false
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    fn add_all_legals<F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        abort_if! {
            self.add_common_legals::<commoner::Pawn, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Lance, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Knight, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Silver, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),

            // doing all of the small gold-like pieces in one step consistently hurts the speed of move generation,
            // so for now I keep separate calls
            self.add_common_legals::<commoner::Gold, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::Tokin, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PLance, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PKnight, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PSilver, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),

            self.add_common_legals::<commoner::Bishop, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Rook, _, IN_CHECK>(mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::PBishop, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PRook, _, IN_CHECK>(mask, PromotionStatus::CannotPromote, listener),
            self.add_king_legals::<_, IN_CHECK>(mask, listener)
        }
        false
    }

    /// Variant-aware move generation for all pieces.
    ///
    /// Splits each piece type into uninfluenced pieces with normal movement and
    /// influenced pieces with donor movement. Antouzai may produce a union of
    /// multiple donor movement types.
    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    fn add_all_legals<F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        mask: BitBoard,
        listener: &mut F,
    ) -> bool {
        use crate::variant_rules::MovementInfluence;

        let color = self.side_to_move();
        let influence = MovementInfluence::compute(self, color);

        // Generate moves for uninfluenced non-king pieces (normal movement).
        let uninfluenced_mask = mask & !influence.has_influence;
        abort_if! {
            self.add_common_legals::<commoner::Pawn, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Lance, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Knight, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Silver, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Gold, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::Tokin, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PLance, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PKnight, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PSilver, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::Bishop, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::Rook, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::Undecided, listener),
            self.add_common_legals::<commoner::PBishop, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener),
            self.add_common_legals::<commoner::PRook, _, IN_CHECK>(uninfluenced_mask, PromotionStatus::CannotPromote, listener)
        }

        // Generate moves for influenced non-king pieces.
        let target_squares = self.target_squares::<IN_CHECK>();
        if !(IN_CHECK && target_squares.is_empty()) {
            let pinned = self.effective_pinned();
            let blockers = self.occupied();
            let has_king = self.has(color, Piece::King);

            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo"
            ))]
            {
                use crate::variant_rules::pseudo_legals_for;

                for &donor_piece in &Piece::ALL {
                    let influenced_squares = influence.influenced_by[donor_piece as usize] & mask;
                    if influenced_squares.is_empty() {
                        continue;
                    }

                    for from in influenced_squares {
                        let actual_piece = self.piece_on(from).unwrap();

                        // King is handled separately because it needs king-safety filtering.
                        if actual_piece == Piece::King {
                            continue;
                        }

                        let mut to =
                            pseudo_legals_for(donor_piece, color, from, blockers) & target_squares;

                        // Handle pins.
                        if pinned.has(from) {
                            if IN_CHECK || !has_king {
                                continue;
                            }
                            to &= line_ray(self.king(color), from);
                        }

                        if !to.is_empty() {
                            let prom_status = if actual_piece.is_promotable() {
                                PromotionStatus::Undecided
                            } else {
                                PromotionStatus::CannotPromote
                            };
                            abort_if!(self.emit_board_moves(
                                color,
                                actual_piece,
                                from,
                                to,
                                prom_status,
                                listener,
                            ));
                        }
                    }
                }
            }

            #[cfg(any(feature = "antouzai", feature = "tenjiku", feature = "anki"))]
            {
                for from in (influence.has_influence & mask) & self.colors(color) {
                    let actual_piece = self.piece_on(from).unwrap();

                    // King is handled separately because it needs king-safety filtering.
                    if actual_piece == Piece::King {
                        continue;
                    }

                    let mut to = influence
                        .effective_movements(actual_piece, from)
                        .pseudo_legals(color, from, blockers)
                        & target_squares;

                    // Handle pins.
                    if pinned.has(from) {
                        if IN_CHECK || !has_king {
                            continue;
                        }
                        to &= line_ray(self.king(color), from);
                    }

                    if !to.is_empty() {
                        let prom_status = if actual_piece.is_promotable() {
                            PromotionStatus::Undecided
                        } else {
                            PromotionStatus::CannotPromote
                        };
                        abort_if!(self.emit_board_moves(
                            color,
                            actual_piece,
                            from,
                            to,
                            prom_status,
                            listener,
                        ));
                    }
                }
            }
        }

        // King moves use effective movement internally.
        abort_if!(self.add_king_legals::<_, IN_CHECK>(mask, listener));

        false
    }

    // Drops
    fn add_drops<P: commoner::Commoner, F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        listener: &mut F,
        target_squares: BitBoard,
    ) -> bool {
        let color = self.side_to_move();
        let piece = P::PIECE;

        debug_assert!(!target_squares.is_empty());

        if self.has_in_hand(color, piece) {
            // limit targets to squares where piece may be dropped
            let mut to: BitBoard = target_squares & drop_zone(color, piece);

            if piece == Piece::Pawn {
                // prevent creating a double-pawn (nifu)
                to &= self.pawnless_files[color as usize];
                if to.is_empty() {
                    return false;
                }
                to = self.filter_illegal_pawn_drop_mates(to);
            }
            if to.is_empty() {
                return false;
            }

            return listener(PieceMoves::Drops { color, piece, to });
        }
        false
    }

    fn add_all_drops<F: FnMut(PieceMoves) -> bool, const IN_CHECK: bool>(
        &self,
        listener: &mut F,
        targets: BitBoard,
    ) -> bool {
        if cfg!(feature = "fushiyo") {
            return false;
        }
        let color = self.side_to_move();
        if targets.is_empty() || self.is_hand_empty(color) {
            return false;
        }
        abort_if! {
            self.add_drops::<commoner::Pawn, _, IN_CHECK>(listener, targets),
            self.add_drops::<commoner::Lance, _, IN_CHECK>(listener, targets),
            self.add_drops::<commoner::Knight, _, IN_CHECK>(listener, targets),

            self.has_in_hand(color, Piece::Silver) &&
                listener(PieceMoves::Drops { color, piece: Piece::Silver, to: targets }),
            self.has_in_hand(color, Piece::Gold) &&
                listener(PieceMoves::Drops { color, piece: Piece::Gold, to: targets }),
            self.has_in_hand(color, Piece::Rook) &&
                listener(PieceMoves::Drops { color, piece: Piece::Rook, to: targets }),
            self.has_in_hand(color, Piece::Bishop) &&
                listener(PieceMoves::Drops { color, piece: Piece::Bishop, to: targets })
        }
        false
    }

    // Public API

    /// Is this move legal?
    #[inline(always)]
    pub fn is_legal(&self, mv: Move) -> bool {
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        self.is_legal_board_move(mv) || self.is_legal_drop(mv)
    }

    /// Is this move a legal drop?
    pub fn is_legal_drop(&self, mv: Move) -> bool {
        if cfg!(feature = "fushiyo") {
            return false;
        }
        if crate::hand_rules::allows_ignored_check() {
            return self
                .generate_capture_king_moves(BitBoard::FULL, false, true, |mvs| mvs.has(mv));
        }
        if !SelectedRule::CAPTURE_TO_HAND
            || self.is_rule_draw()
            || self.immediate_winner().is_some()
        {
            return false;
        }
        if let Move::Drop { piece, to } = mv {
            let color = self.side_to_move();

            if piece as usize >= Piece::HAND_NUM
                || !self.has_in_hand(color, piece)
                || self.occupied().has(to)
                || no_fly_zone(color, piece).has(to)
                || (piece == Piece::Pawn && !self.pawn_drop_ok(color, to))
            {
                return false;
            }

            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "tenjiku-mate",
                feature = "anki"
            ))]
            {
                // The neko variants must always verify king safety: a drop can
                // re-segment a run and expose our king even when not in check.
                #[cfg(any(
                    feature = "neko",
                    feature = "nekoneko",
                    feature = "yokoneko",
                    feature = "yokonekoneko",
                    feature = "tenkyo",
                    feature = "tenjiku",
                    feature = "tenjiku-mate",
                    feature = "anki"
                ))]
                let resolves_check = self.variant_move_resolves_check(mv);
                #[cfg(not(any(
                    feature = "neko",
                    feature = "nekoneko",
                    feature = "yokoneko",
                    feature = "yokonekoneko",
                    feature = "tenkyo",
                    feature = "tenjiku",
                    feature = "tenjiku-mate",
                    feature = "anki"
                )))]
                let resolves_check = if self.checkers.is_empty() {
                    // A drop can grant an adjacent enemy new movement in the
                    // enemy-donor variants, so recheck its post-move king safety.
                    #[cfg(any(feature = "taimen", feature = "haimen"))]
                    {
                        self.enemy_donor_move_safe(mv, self.enemy_donor_axis())
                    }
                    #[cfg(not(any(feature = "taimen", feature = "haimen")))]
                    {
                        true
                    }
                } else {
                    self.variant_move_resolves_check(mv)
                };
                if !resolves_check {
                    return false;
                }
                return piece != Piece::Pawn || !self.is_illegal_mate_by_pawn_drop(to);
            }

            #[cfg(not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "tenjiku-mate",
                feature = "anki"
            )))]
            {
                let resolves_check = match self.checkers.len() {
                    0 => true,
                    1 => self.target_drops::<true>().has(to),
                    _ => false,
                };
                if !resolves_check {
                    return false;
                }
                return piece != Piece::Pawn || !self.is_illegal_mate_by_pawn_drop(to);
            }
        }
        false
    }

    /// Is this move a legal board move?
    #[cfg(feature = "tenjiku-mate")]
    pub fn is_legal_board_move(&self, mv: Move) -> bool {
        let Move::BoardMove { from, .. } = mv else {
            return false;
        };
        self.generate_board_moves_for(from.bitboard(), |moves| moves.has(mv))
    }

    /// Is this move a legal board move?
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    pub fn is_legal_board_move(&self, mv: Move) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self
                .generate_capture_king_moves(BitBoard::FULL, true, false, |mvs| mvs.has(mv));
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        if let Move::BoardMove {
            from,
            to,
            promotion,
        } = mv
        {
            let color = self.side_to_move();
            let our_pieces = self.colors(color);

            if our_pieces.has(to) || !our_pieces.has(from) {
                return false;
            }

            let piece = match self.piece_on(from) {
                Some(piece) => piece,
                None => return false,
            };

            if piece == Piece::King {
                if promotion {
                    return false;
                }
                if !self.king_destination_mask(color).has(to) {
                    return false;
                }
                return self.king_is_legal(color, from, to);
            }

            if promotion {
                // `from` or `to` must be in the promotion zone
                let zone = prom_zone(color);
                if !piece.is_promotable() || !(zone.has(to) || zone.has(from)) {
                    return false;
                }
            } else if piece.must_promote(color, to) {
                return false;
            }

            // pinned piece are not allowed to move off the attack ray
            // but are allowed to move along that ray (when not in check)
            if self.pinned.has(from) && !line_ray(self.king(color), from).has(to) {
                return false;
            }

            // get permitted to-squares depending on checkers
            let target_squares: BitBoard = match self.checkers.len() {
                0 => self.target_squares::<false>(),
                1 => self.target_squares::<true>(),
                _ => return false, // if there are 2 checkers, King needed to move
            };

            // piece needs to move to a target square
            let attacks: BitBoard;
            match piece {
                Piece::Pawn => {
                    return (target_squares & pawn_attacks(color, from)).has(to);
                }
                Piece::Knight => {
                    return (target_squares & knight_attacks(color, from)).has(to);
                }
                Piece::Silver => {
                    return (target_squares & silver_attacks(color, from)).has(to);
                }
                Piece::Lance => {
                    attacks = lance_pseudo_attacks(color, from);
                    return (target_squares & attacks).has(to)
                        && (get_between_rays(from, to) & self.occupied()).is_empty();
                }
                Piece::Rook => {
                    attacks = rook_pseudo_attacks(from);
                    return (target_squares & attacks).has(to)
                        && (get_between_rays(from, to) & self.occupied()).is_empty();
                }
                Piece::PRook => {
                    attacks = rook_pseudo_attacks(from) | king_attacks(color, from);
                    return (target_squares & attacks).has(to)
                        && (get_between_rays(from, to) & self.occupied()).is_empty();
                }
                Piece::Bishop => {
                    attacks = bishop_pseudo_attacks(from);
                    return (target_squares & attacks).has(to)
                        && (get_between_rays(from, to) & self.occupied()).is_empty();
                }
                Piece::PBishop => {
                    attacks = bishop_pseudo_attacks(from) | king_attacks(color, from);
                    return (target_squares & attacks).has(to)
                        && (get_between_rays(from, to) & self.occupied()).is_empty();
                }
                Piece::King => {
                    return false; // cannot happen
                }
                _ => {
                    // Gold or promoted small pieces
                    return (target_squares & gold_attacks(color, from)).has(to);
                }
            }
        }
        false
    }

    /// Variant-aware legality check for a board move.
    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    pub fn is_legal_board_move(&self, mv: Move) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self
                .generate_capture_king_moves(BitBoard::FULL, true, false, |mvs| mvs.has(mv));
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        if let Move::BoardMove {
            from,
            to,
            promotion,
        } = mv
        {
            let color = self.side_to_move();
            let our_pieces = self.colors(color);

            if our_pieces.has(to) || !our_pieces.has(from) {
                return false;
            }

            let piece = match self.piece_on(from) {
                Some(piece) => piece,
                None => return false,
            };

            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo"
            ))]
            let moves = crate::variant_rules::pseudo_legals_for(
                crate::variant_rules::effective_piece(self, color, from),
                color,
                from,
                self.occupied(),
            );
            #[cfg(any(feature = "antouzai", feature = "tenjiku", feature = "anki"))]
            let moves = crate::variant_rules::effective_movements(self, color, from).pseudo_legals(
                color,
                from,
                self.occupied(),
            );

            if piece == Piece::King {
                if promotion {
                    return false;
                }
                // King uses effective movement, but must still be safe.
                let candidate = moves & !our_pieces & self.king_destination_mask(color);
                if !candidate.has(to) {
                    return false;
                }
                return self.variant_king_safe_on(to);
            }

            if promotion {
                let zone = prom_zone(color);
                if !(zone.has(to) || zone.has(from)) {
                    return false;
                }
            } else if piece.must_promote(color, to) {
                return false;
            }

            if piece == Piece::Pawn && self.pawn_move_would_be_nifu(color, from, to, promotion) {
                return false;
            }

            // Pinned piece restriction. Donor-axis pieces are excluded from the
            // hard pin filter in enemy-donor variants (the pin may be a false pin)
            // and are revalidated by the post-move replay below instead.
            if self.effective_pinned().has(from) && !line_ray(self.king(color), from).has(to) {
                return false;
            }

            // Use effective movement type for move validation.
            if !moves.has(to) {
                return false;
            }

            // In the neko variants any move can re-segment a run and expose our
            // king (pins are not tracked), so always verify king safety.
            #[cfg(any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            ))]
            return self.variant_move_resolves_check(mv);

            #[cfg(not(any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            )))]
            {
                // When not in check, ordinary variants are already safe at this point.
                // Enemy-donor variants still need a post-move recheck because moving our
                // own piece can change an adjacent enemy's effective movement (and thus
                // expose our king) even though nothing was pinned and we were not in check.
                #[cfg(any(feature = "taimen", feature = "haimen"))]
                if self.checkers.is_empty() {
                    return self.enemy_donor_move_safe(mv, self.enemy_donor_axis());
                }
                #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
                if self.checkers.is_empty() {
                    return self.same_side_donor_capture_safe(mv);
                }
                #[cfg(not(any(
                    feature = "annan",
                    feature = "anhoku",
                    feature = "antouzai",
                    feature = "taimen",
                    feature = "haimen"
                )))]
                if self.checkers.is_empty() {
                    return true;
                }
                return self.variant_move_resolves_check(mv);
            }
        }
        false
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    fn king_is_legal(&self, color: Color, from: Square, to: Square) -> bool {
        if !(king_attacks(color, from) & !self.colors(color)).has(to) {
            false
        } else {
            self.king_safe_on(to)
        }
    }

    /// Generate all legal board moves and drops given a position in no particular order.
    ///
    /// To retrieve moves, a `listener` callback must be passed that receives [`PieceMoves`].
    /// If you use the listener to update local state, then please remember that it may be
    /// called back several times by this function.
    ///
    /// Standard shogi groups moves by piece and promotion status. Rules with
    /// post-move safety filtering may instead call the listener once per move.
    ///
    /// If the side_to_move is in check, and has no legal-moves, the listener will not be
    /// called. Normally this means the side_to_move has been checkmated. There is no stalemate
    /// in Shogi, however. If the side_to_move has no legal moves, they simply lose.
    ///
    /// The listener can interrupt and stop move generation early by returning `true`.
    /// This function will then also return `true`. Otherwise, the function eventually
    /// returns `false` indicating that no more callbacks are to be expected.
    ///
    /// Note that the function signature requires `listener` to be passed as mutable (`mut`).
    /// This is because the `FnMut` trait allows the closure to mutate its captured environment,
    /// and passing it as mutable simplifies the implementation of move generation. The
    /// implementation may call the `listener` multiple times, but it will never actually
    /// modify the `listener` object itself.
    ///
    /// # Examples
    ///
    #[cfg_attr(
        not(any(
            feature = "variant-board",
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )),
        doc = "```"
    )]
    #[cfg_attr(
        any(
            feature = "variant-board",
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ),
        doc = "```ignore"
    )]
    /// # use haitaka::*;
    /// let board = Board::startpos();
    /// let mut total_moves = 0;
    /// board.generate_moves(|moves| {
    ///     // Done this way for demonstration.
    ///     // Actual counting is best done in bulk with moves.len().
    ///     for _mv in moves {
    ///         total_moves += 1;
    ///     }
    ///     false
    /// });
    /// assert_eq!(total_moves, 30);
    /// ```
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )))]
    pub fn generate_moves(&self, mut listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, true, true, listener);
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        abort_if! {
            self.generate_drops(&mut listener),
            self.generate_board_moves(&mut listener)
        }
        false
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))]
    pub fn generate_moves(&self, mut listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, true, true, listener);
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        // The neko variants always go through the king-safety-filtered drop and
        // board-move generators (see `generate_drops`/`generate_board_moves_for`),
        // so there is no separate in-check evasion path here.
        #[cfg(not(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )))]
        if !self.checkers.is_empty() {
            return self.generate_variant_evasions(&mut listener);
        }

        abort_if! {
            self.generate_drops(&mut listener),
            self.generate_board_moves(&mut listener)
        }
        false
    }

    /// Generate all legal board moves.
    pub fn generate_board_moves(&self, listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if self.is_rule_draw() {
            return false;
        }
        debug_assert!(self.inner.hash() != 0);
        self.generate_board_moves_for(BitBoard::FULL, listener)
    }

    /// Generates moves for a subset of pieces.
    ///
    /// Argument `mask` is used to select the subset of pieces.
    ///
    /// # Examples
    ///
    #[cfg_attr(
        not(any(
            feature = "variant-board",
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )),
        doc = "```"
    )]
    #[cfg_attr(
        any(
            feature = "variant-board",
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        ),
        doc = "```ignore"
    )]
    /// # use haitaka::*;
    /// let board = Board::startpos();
    /// let pawns = board.pieces(Piece::Pawn);
    /// let mut pawn_moves = 0;
    /// board.generate_board_moves_for(pawns, |moves| {
    ///     // Done this way for demonstration.
    ///     // Actual counting is best done in bulk with moves.len().
    ///     for _mv in moves {
    ///         pawn_moves += 1;
    ///     }
    ///     false
    /// });
    /// assert_eq!(pawn_moves, 9);
    /// ```
    pub fn generate_board_moves_for(
        &self,
        mask: BitBoard,
        listener: impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        if self.immediate_winner().is_some() {
            return false;
        }
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(mask, true, false, listener);
        }
        self.generate_board_moves_for_without_outcome(mask, listener)
    }

    fn generate_board_moves_for_without_outcome(
        &self,
        mask: BitBoard,
        mut listener: impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        if self.is_rule_draw() {
            return false;
        }
        // Generate candidates without an evasion mask, then verify king
        // safety on the post-move position.
        #[cfg(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        ))]
        {
            #[cfg(feature = "donor-category")]
            let mut pins = None;
            let mut filter = |mvs: PieceMoves| {
                self.emit_king_safe_moves(
                    mvs,
                    #[cfg(feature = "donor-category")]
                    &mut pins,
                    &mut listener,
                )
            };
            return self.add_all_legals::<_, false>(mask, &mut filter);
        }

        #[cfg(not(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )))]
        {
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen"
            ))]
            if !self.checkers.is_empty() {
                return self.generate_variant_board_evasions(mask, &mut listener);
            }

            // Not in check: enemy-donor variants still need per-move safety rechecks
            // for moves that can change an adjacent enemy's effective movement.
            #[cfg(any(feature = "taimen", feature = "haimen"))]
            return self.generate_enemy_donor_safe_board(mask, &mut listener);

            #[cfg(any(feature = "annan", feature = "anhoku", feature = "antouzai"))]
            return self.generate_same_side_donor_safe_board(mask, &mut listener);

            #[cfg(not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen"
            )))]
            match self.checkers.len() {
                0 => self.add_all_legals::<_, false>(mask, &mut listener),
                1 => self.add_all_legals::<_, true>(mask, &mut listener),
                _ => self.add_king_legals::<_, true>(mask, &mut listener),
            }
        }
    }

    /// Generate all drops in no particular order.
    ///
    /// # Examples
    ///
    // Enemy-donor variants (taimen/haimen) recheck each drop individually and may
    // reject some. The replay-filtered variants can also emit one callback per
    // drop instead of grouping all destinations, so the batching example is
    // ignored for those builds.
    #[cfg_attr(
        not(any(
            feature = "variant-board",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )),
        doc = "```"
    )]
    #[cfg_attr(
        any(
            feature = "variant-board",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        ),
        doc = "```ignore"
    )]
    /// use haitaka::*;
    /// let sfen: & str = "lnsgk2nl/1r4gs1/p1pppp1pp/1p4p2/7P1/2P6/PP1PPPP1P/1SG4R1/LN2KGSNL b Bb 11";
    /// let board = Board::from_sfen(sfen).unwrap();
    /// assert_eq!(board.side_to_move(), Color::Black);
    /// let hand = board.hand(Color::Black);
    /// assert_eq!(hand[Piece::Bishop as usize], 1);
    /// let empty_squares = !board.occupied();
    /// let mut num_drops = 0;
    /// board.generate_drops(|moves| {
    ///     // should be able to drop the Bishop on every empty square
    ///     if let PieceMoves::Drops { color, piece, to } = moves {
    ///         assert_eq!(to, empty_squares);
    ///     } else {
    ///         assert!(false);
    ///     }
    ///     for mv in moves {
    ///         assert!(mv.is_drop());
    ///         num_drops += 1;
    ///     }
    ///     false
    /// });
    /// assert_eq!(num_drops, empty_squares.len());
    /// ```
    pub fn generate_drops(&self, listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if !SelectedRule::CAPTURE_TO_HAND
            || self.is_rule_draw()
            || self.immediate_winner().is_some()
        {
            return false;
        }
        if cfg!(feature = "fushiyo") {
            return false;
        }
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, false, true, listener);
        }
        self.generate_drops_without_outcome(listener)
    }

    fn generate_drops_without_outcome(&self, mut listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if !SelectedRule::CAPTURE_TO_HAND {
            return false;
        }
        // These rules try every drop square and verify king safety after the drop.
        #[cfg(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        ))]
        {
            let targets = !self.occupied();
            #[cfg(feature = "donor-category")]
            let mut pins = None;
            let mut filter = |mvs: PieceMoves| {
                self.emit_king_safe_moves(
                    mvs,
                    #[cfg(feature = "donor-category")]
                    &mut pins,
                    &mut listener,
                )
            };
            self.add_all_drops::<_, false>(&mut filter, targets)
        }

        #[cfg(not(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )))]
        {
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen"
            ))]
            if !self.checkers.is_empty() {
                return self.generate_variant_drop_evasions(&mut listener, None);
            }

            // Not in check: a drop can grant an adjacent enemy new movement in the
            // enemy-donor variants, so recheck post-move king safety per drop.
            #[cfg(any(feature = "taimen", feature = "haimen"))]
            return self.generate_enemy_donor_safe_drops(None, &mut listener);

            #[cfg(not(any(feature = "taimen", feature = "haimen")))]
            match self.checkers.len() {
                0 => {
                    let targets = !self.occupied();
                    self.add_all_drops::<_, false>(&mut listener, targets)
                }
                1 => {
                    let targets = self.target_drops::<true>();
                    self.add_all_drops::<_, true>(&mut listener, targets)
                }
                _ => false,
            }
        }
    }

    /// Generate all drops for a particular piece.
    pub fn generate_drops_for(
        &self,
        piece: Piece,
        mut listener: impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        if cfg!(feature = "fushiyo") {
            return false;
        }
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, false, true, |mvs| {
                if let PieceMoves::Drops { piece: p, .. } = mvs {
                    if p == piece {
                        return listener(mvs);
                    }
                }
                false
            });
        }
        if !SelectedRule::CAPTURE_TO_HAND
            || self.is_rule_draw()
            || self.immediate_winner().is_some()
        {
            return false;
        }
        // These rules try every drop square and verify king safety after the drop.
        #[cfg(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        ))]
        {
            let dst = !self.occupied();
            #[cfg(feature = "donor-category")]
            let mut pins = None;
            let mut filter = |mvs: PieceMoves| {
                self.emit_king_safe_moves(
                    mvs,
                    #[cfg(feature = "donor-category")]
                    &mut pins,
                    &mut listener,
                )
            };
            match piece {
                Piece::Pawn => self.add_drops::<commoner::Pawn, _, false>(&mut filter, dst),
                Piece::Lance => self.add_drops::<commoner::Lance, _, false>(&mut filter, dst),
                Piece::Knight => self.add_drops::<commoner::Knight, _, false>(&mut filter, dst),
                Piece::Silver => self.add_drops::<commoner::Silver, _, false>(&mut filter, dst),
                Piece::Gold => self.add_drops::<commoner::Gold, _, false>(&mut filter, dst),
                Piece::Rook => self.add_drops::<commoner::Rook, _, false>(&mut filter, dst),
                Piece::Bishop => self.add_drops::<commoner::Bishop, _, false>(&mut filter, dst),
                _ => false, // Other pieces cannot be dropped
            }
        }

        #[cfg(not(any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )))]
        {
            let num_checkers = self.checkers.len();
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "antouzai",
                feature = "taimen",
                feature = "haimen"
            ))]
            if num_checkers > 0 {
                return self.generate_variant_drop_evasions(&mut listener, Some(piece));
            }

            // Not in check: enemy-donor variants recheck post-move king safety per drop.
            #[cfg(any(feature = "taimen", feature = "haimen"))]
            return self.generate_enemy_donor_safe_drops(Some(piece), &mut listener);

            #[cfg(not(any(feature = "taimen", feature = "haimen")))]
            if num_checkers == 0 {
                let dst = !self.occupied();
                match piece {
                    Piece::Pawn => self.add_drops::<commoner::Pawn, _, false>(&mut listener, dst),
                    Piece::Lance => self.add_drops::<commoner::Lance, _, false>(&mut listener, dst),
                    Piece::Knight => {
                        self.add_drops::<commoner::Knight, _, false>(&mut listener, dst)
                    }
                    Piece::Silver => {
                        self.add_drops::<commoner::Silver, _, false>(&mut listener, dst)
                    }
                    Piece::Gold => self.add_drops::<commoner::Gold, _, false>(&mut listener, dst),
                    Piece::Rook => self.add_drops::<commoner::Rook, _, false>(&mut listener, dst),
                    Piece::Bishop => {
                        self.add_drops::<commoner::Bishop, _, false>(&mut listener, dst)
                    }
                    _ => false, // Other pieces cannot be dropped
                }
            } else if num_checkers == 1 {
                let dst = self.target_drops::<true>();
                match piece {
                    Piece::Pawn => self.add_drops::<commoner::Pawn, _, true>(&mut listener, dst),
                    Piece::Lance => self.add_drops::<commoner::Lance, _, true>(&mut listener, dst),
                    Piece::Knight => {
                        self.add_drops::<commoner::Knight, _, true>(&mut listener, dst)
                    }
                    Piece::Silver => {
                        self.add_drops::<commoner::Silver, _, true>(&mut listener, dst)
                    }
                    Piece::Gold => self.add_drops::<commoner::Gold, _, true>(&mut listener, dst),
                    Piece::Rook => self.add_drops::<commoner::Rook, _, true>(&mut listener, dst),
                    Piece::Bishop => {
                        self.add_drops::<commoner::Bishop, _, true>(&mut listener, dst)
                    }
                    _ => false, // Other pieces cannot be dropped
                }
            } else {
                // there is more than one checker, so no drops are legal
                false
            }
        }
    }

    /// Generate checks for side-to-move.
    ///
    /// This function will call the `listener` callback multiple times. The listener can interrupt
    /// further processing by returning true. Otherwise, the function will generate all remaining
    /// checks and eventually return false.
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    pub fn generate_checks(&self, mut listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, true, true, |mvs| {
                for mv in mvs {
                    let mut child = self.clone();
                    child.play_unchecked(mv);
                    if !child.checkers().is_empty()
                        || child.immediate_winner() == Some(self.side_to_move())
                    {
                        let single = match mv {
                            Move::Drop { piece, to } => PieceMoves::Drops {
                                color: self.side_to_move(),
                                piece,
                                to: to.bitboard(),
                            },
                            Move::BoardMove {
                                from,
                                to,
                                promotion,
                            } => PieceMoves::BoardMoves {
                                color: self.side_to_move(),
                                piece: self.piece_on(from).unwrap(),
                                from,
                                to: to.bitboard(),
                                prom_status: if promotion {
                                    PromotionStatus::MustPromote
                                } else {
                                    PromotionStatus::CannotPromote
                                },
                            },
                        };
                        if listener(single) {
                            return true;
                        }
                    }
                }
                false
            });
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        let color = self.side_to_move();
        let their_color = !color;
        if !self.has(their_color, Piece::King) {
            return false;
        }

        let occ = self.occupied();
        let ours = self.colors(color);
        let empty = !occ;

        let their_king = self.king(their_color);
        let their_ring = king_attacks(color, their_king);

        let rook_attacks = get_rook_moves(their_color, their_king, occ);
        let bishop_attacks = get_bishop_moves(their_color, their_king, occ);

        //
        // get all squares from which their King could be put in check
        //
        let mut attacks = [BitBoard::EMPTY; Piece::ALL.len()];
        for piece in Piece::ALL {
            attacks[piece as usize] = match piece {
                Piece::Pawn => pawn_attacks(their_color, their_king),
                Piece::Knight => knight_attacks(their_color, their_king),
                Piece::Silver => silver_attacks(their_color, their_king),
                Piece::Gold | Piece::Tokin | Piece::PLance | Piece::PKnight | Piece::PSilver => {
                    gold_attacks(their_color, their_king)
                }
                Piece::Lance => get_lance_moves(their_color, their_king, occ),
                Piece::Rook => rook_attacks,
                Piece::Bishop => bishop_attacks,
                Piece::PRook => rook_attacks | their_ring,
                Piece::PBishop => bishop_attacks | their_ring,
                _ => BitBoard::EMPTY,
            }
        }

        //
        // generate drops
        //
        let hand = self.hand(color);
        for index in 0..Piece::HAND_NUM {
            if hand[index] > 0 {
                let piece = Piece::index_const(index);
                let mut to = attacks[index] & empty;

                if piece == Piece::Pawn {
                    // avoid nifu
                    to &= self.pawnless_files[color as usize];
                    to = self.filter_illegal_pawn_drop_mates(to);
                }

                if !to.is_empty() && listener(PieceMoves::Drops { color, piece, to }) {
                    return true;
                }
            }
        }

        //
        // prep work for "discovered checks"
        //
        let rooks = self.pieces(Piece::Rook) | self.pieces(Piece::PRook);
        let bishops = self.pieces(Piece::Bishop) | self.pieces(Piece::PBishop);
        let lances = self.pieces(Piece::Lance);
        let our_sliders = ours & (rooks | bishops | lances);

        let mut off_the_x_ray: [Option<BitBoard>; Square::NUM] = [None; Square::NUM];

        for slider in our_sliders {
            let between = get_between_rays(slider, their_king);
            let pinners = between & ours;
            if pinners.len() == 1 {
                let from = pinners.next_square().unwrap();
                off_the_x_ray[from as usize] = Some(!between);
            }
        }

        //
        // generate checks with board moves
        //
        self.generate_board_moves(|mvs| {
            if let PieceMoves::BoardMoves {
                color,
                piece,
                from,
                to,
                prom_status,
            } = mvs
            {
                // Discovered checks
                if let Some(checks) = off_the_x_ray[from as usize] {
                    let xray_checks = to & checks;
                    if !xray_checks.is_empty()
                        && listener(PieceMoves::BoardMoves {
                            color,
                            piece,
                            from,
                            to: xray_checks,
                            prom_status,
                        })
                    {
                        return true;
                    }
                    let to = to ^ xray_checks;
                    if to.is_empty() {
                        return false;
                    }
                    // Continue with the remaining checks
                    return Self::filter_checks_by_promotion_status(
                        color,
                        piece,
                        from,
                        to,
                        prom_status,
                        &attacks,
                        &mut listener,
                    );
                }
                // Normal checks
                return Self::filter_checks_by_promotion_status(
                    color,
                    piece,
                    from,
                    to,
                    prom_status,
                    &attacks,
                    &mut listener,
                );
            }
            false
        });
        false
    }

    // Helper function to handle all PromotionStatus variants
    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )))]
    fn filter_checks_by_promotion_status(
        color: Color,
        piece: Piece,
        from: Square,
        to: BitBoard,
        prom_status: PromotionStatus,
        attacks: &[BitBoard],
        listener: &mut impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        match prom_status {
            PromotionStatus::CannotPromote => {
                let checks = to & attacks[piece as usize];
                if !checks.is_empty()
                    && listener(PieceMoves::BoardMoves {
                        color,
                        piece,
                        from,
                        to: checks,
                        prom_status,
                    })
                {
                    return true;
                }
            }
            PromotionStatus::Undecided | PromotionStatus::MayPromote => {
                let checks = to & attacks[piece as usize];
                if !checks.is_empty()
                    && listener(PieceMoves::BoardMoves {
                        color,
                        piece,
                        from,
                        to: checks,
                        prom_status: PromotionStatus::CannotPromote,
                    })
                {
                    return true;
                }
                // See if we also can give check with a promotion.
                // If `from` is in the promotion zone, promotion is valid on all moves.
                let zone = prom_zone(color);
                let promo_checks = if zone.has(from) {
                    to & attacks[piece.promote() as usize]
                } else {
                    to & attacks[piece.promote() as usize] & zone
                };
                if !promo_checks.is_empty() {
                    return listener(PieceMoves::BoardMoves {
                        color,
                        piece,
                        from,
                        to: promo_checks,
                        prom_status: PromotionStatus::MustPromote,
                    });
                }
            }
            PromotionStatus::MustPromote => {
                let checks = to & attacks[piece.promote() as usize];
                if !checks.is_empty()
                    && listener(PieceMoves::BoardMoves {
                        color,
                        piece,
                        from,
                        to: checks,
                        prom_status,
                    })
                {
                    return true;
                }
            }
        }
        false
    }

    /// Variant-aware check generation.
    ///
    /// Uses a generate-and-filter approach: generates all legal moves, then plays
    /// each one to see if it results in check. Less optimized than the normal version
    /// but correct for variants where effective movement types are dynamic.
    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    ))]
    pub fn generate_checks(&self, mut listener: impl FnMut(PieceMoves) -> bool) -> bool {
        if crate::hand_rules::allows_ignored_check() {
            return self.generate_capture_king_moves(BitBoard::FULL, true, true, |mvs| {
                for mv in mvs {
                    let mut child = self.clone();
                    child.play_unchecked(mv);
                    if !child.checkers().is_empty()
                        || child.immediate_winner() == Some(self.side_to_move())
                    {
                        let single = match mv {
                            Move::Drop { piece, to } => PieceMoves::Drops {
                                color: self.side_to_move(),
                                piece,
                                to: to.bitboard(),
                            },
                            Move::BoardMove {
                                from,
                                to,
                                promotion,
                            } => PieceMoves::BoardMoves {
                                color: self.side_to_move(),
                                piece: self.piece_on(from).unwrap(),
                                from,
                                to: to.bitboard(),
                                prom_status: if promotion {
                                    PromotionStatus::MustPromote
                                } else {
                                    PromotionStatus::CannotPromote
                                },
                            },
                        };
                        if listener(single) {
                            return true;
                        }
                    }
                }
                false
            });
        }
        if self.is_rule_draw() || self.immediate_winner().is_some() {
            return false;
        }
        let their_color = !self.side_to_move();
        if !self.has(their_color, Piece::King) {
            return false;
        }

        self.generate_moves(|mvs| {
            match mvs {
                PieceMoves::BoardMoves {
                    color, piece, from, ..
                } => {
                    let mut check_tos = BitBoard::EMPTY;
                    let mut check_prom_tos = BitBoard::EMPTY;

                    for mv in mvs {
                        if self.variant_move_gives_check(mv) {
                            if let Move::BoardMove { to, promotion, .. } = mv {
                                if promotion {
                                    check_prom_tos |= to.bitboard();
                                } else {
                                    check_tos |= to.bitboard();
                                }
                            }
                        }
                    }

                    // Emit non-promotion checks
                    if !check_tos.is_empty()
                        && listener(PieceMoves::BoardMoves {
                            color,
                            piece,
                            from,
                            to: check_tos,
                            prom_status: PromotionStatus::CannotPromote,
                        })
                    {
                        return true;
                    }
                    // Emit promotion checks
                    if !check_prom_tos.is_empty()
                        && listener(PieceMoves::BoardMoves {
                            color,
                            piece,
                            from,
                            to: check_prom_tos,
                            prom_status: PromotionStatus::MustPromote,
                        })
                    {
                        return true;
                    }
                }
                PieceMoves::Drops { color, piece, .. } => {
                    let mut check_tos = BitBoard::EMPTY;
                    for mv in mvs {
                        if self.variant_move_gives_check(mv) {
                            if let Move::Drop { to, .. } = mv {
                                check_tos |= to.bitboard();
                            }
                        }
                    }
                    if !check_tos.is_empty()
                        && listener(PieceMoves::Drops {
                            color,
                            piece,
                            to: check_tos,
                        })
                    {
                        return true;
                    }
                }
            }
            false
        })
    }
}
