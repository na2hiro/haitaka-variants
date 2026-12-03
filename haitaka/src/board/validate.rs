use crate::*;

macro_rules! soft_assert {
    ($expr:expr) => {
        if !$expr {
            return false;
        }
    };
}

impl Board {
    /// Canonical implementation of board validity. Used for debugging.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn validity_check(&self, for_tsume: bool) -> bool {
        soft_assert!(self.is_valid(for_tsume));
        soft_assert!(self.piece_counts_are_valid());
        soft_assert!(self.checkers_and_pins_are_valid());
        soft_assert!(self.move_number_is_valid());
        true
    }

    /// Check if the board position is valid.
    ///
    /// This does not validate checkers and pins, but does verify that the opponent's
    /// King is not in check.
    ///
    /// If the `for_tsume` flag is set, we check the validity the position for a
    /// Tsume Shogi problem. In this case, we do not require the presence of Sente's King.
    pub(super) fn is_valid(&self, for_tsume: bool) -> bool {
        // Piece bitboards should not overlap.
        let mut occupied = BitBoard::EMPTY;
        for &piece in &Piece::ALL {
            let pieces = self.pieces(piece);
            soft_assert!((pieces & occupied).is_empty());
            occupied |= pieces;
        }

        // Colors should not overlap
        let whites = self.colors(Color::White);
        let blacks = self.colors(Color::Black);
        soft_assert!((whites & blacks).is_empty());

        // Occupied should match
        soft_assert!(occupied == self.occupied());

        for &color in &Color::ALL {
            let pieces = self.colors(color);
            soft_assert!(pieces.len() <= if cfg!(feature = "zoshoku") { 81 } else { 39 });
            if !for_tsume || self.has(color, Piece::King) {
                soft_assert!(
                    (pieces & self.pieces(Piece::King)).len() == 1
                        || (crate::hand_rules::allows_ignored_check()
                            && (self.captured_king_winner().is_some()
                                || self.hand_rule_winner().is_some())
                            && (pieces & self.pieces(Piece::King)).len() <= 1)
                );
            }

            let pawns = pieces & self.pieces(Piece::Pawn);
            let knights = pieces & self.pieces(Piece::Knight);
            let lances = pieces & self.pieces(Piece::Lance);

            let badlands_pawns = no_fly_zone(color, Piece::Pawn);
            let badlands_knights = no_fly_zone(color, Piece::Knight);

            soft_assert!((pawns & badlands_pawns).is_empty());
            soft_assert!((lances & badlands_pawns).is_empty());
            soft_assert!((knights & badlands_knights).is_empty());
        }

        // make sure we have two Kings on board, unless this is a Tsume position
        if !for_tsume {
            soft_assert!(
                self.pieces(Piece::King).len() == 2
                    || (crate::hand_rules::allows_ignored_check()
                        && (self.captured_king_winner().is_some()
                            || self.hand_rule_winner().is_some()))
            );
        } else {
            soft_assert!(self.pieces(Piece::King).len() <= 2);
        }

        // In standard Shogi, touching Kings are always illegal. In influence
        // variants a King can receive non-King movement, so adjacency itself is
        // legal unless the variant-aware check below finds an effective attack.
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
        if !crate::hand_rules::allows_ignored_check()
            && (!for_tsume || self.has(Color::Black, Piece::King))
        {
            let white_king_square = self.king(Color::White);
            let black_king_square = self.king(Color::Black);
            let white_king_moves = king_attacks(Color::White, white_king_square);
            soft_assert!(!white_king_moves.has(black_king_square));
        }

        // opponent should not be in check
        // their_checkers is set to the BitBoard of all opponent's pieces attacking our King
        let (their_checkers, _) = self.calculate_checkers_and_pins(!self.side_to_move());
        soft_assert!(crate::hand_rules::allows_ignored_check() || their_checkers.is_empty());

        true
    }

    /// Are the piece counts valid?
    ///
    /// This checks whether or not the total number of pieces is correct,
    /// looking at all piece types except King, summing the number of pieces
    /// in both hands and on the board and comparing that to the expected number.
    /// In order to also support handicap games (without too much fuss), we
    /// only check that the piece count does not exceed the expected maximum.
    pub(super) fn piece_counts_are_valid(&self) -> bool {
        if SelectedRule::GOLD_AGGREGATE_INVENTORY {
            soft_assert!(self.hands().iter().flatten().all(|&n| n == 0));
            soft_assert!(self.occupied().len() as usize <= SelectedRule::MAX_BOARD_PIECES);
            for piece in Piece::ALL {
                let count = self.pieces(piece).len() as usize;
                soft_assert!(
                    count == 0 || SelectedRule::ALLOWED_PIECES & (1 << piece as usize) != 0
                );
                if piece != Piece::Gold && (piece as usize) < Piece::HAND_NUM {
                    soft_assert!(count <= SelectedRule::INVENTORY[piece as usize] as usize);
                }
            }
            return true;
        }
        let &hands = self.hands();
        if cfg!(feature = "share") && hands[0] != hands[1] {
            return false;
        }
        if cfg!(feature = "fushiyo") && hands.iter().flatten().any(|&n| n != 0) {
            return false;
        }
        if !crate::hand_rules::allows_ignored_check()
            && self
                .hands()
                .iter()
                .any(|hand| hand[Piece::King as usize] != 0)
        {
            return false;
        }
        if self.hands().iter().any(|hand| {
            hand.iter()
                .enumerate()
                .any(|(i, &n)| i > Piece::King as usize && n != 0)
        }) {
            return false;
        }
        if cfg!(any(feature = "babanuki", feature = "suika"))
            && self.hands().iter().flatten().any(|&n| n > 1)
        {
            return false;
        }
        if cfg!(feature = "suika") {
            let total = u64::from(self.occupied().len())
                + self
                    .hands()
                    .iter()
                    .flatten()
                    .map(|&n| u64::from(n))
                    .sum::<u64>();
            return total <= 40;
        }
        if cfg!(feature = "zoshoku") {
            return true;
        }
        for index in 0..Piece::HAND_NUM {
            let piece = Piece::index_const(index);
            debug_assert!(piece != Piece::King);

            let num_board_pieces = (self.pieces(piece) | self.pieces(piece.promote())).len() as u8;
            let max_num = SelectedRule::INVENTORY[index];
            let sum = u64::from(hands[0][index])
                + if cfg!(feature = "share") {
                    0
                } else {
                    u64::from(hands[1][index])
                }
                + u64::from(num_board_pieces);

            soft_assert!(sum <= u64::from(max_num));
        }
        true
    }

    /// Assign all remaining pieces to White's hand. Used in setting up Tsume Shogi positions.
    pub(super) fn piece_counts_make_valid(&mut self) {
        let &hands = self.hands();
        for index in 0..7 {
            let piece = Piece::index_const(index);
            let num = (self.pieces(piece) | self.pieces(piece.promote())).len() as u8;
            let sum = hands[0][index] + hands[1][index] + u32::from(num);
            let missing = u32::from(SelectedRule::INVENTORY[index]).saturating_sub(sum);
            self.unchecked_set_hand(Color::White, piece, missing);
        }
    }

    pub(super) fn checkers_and_pins_are_valid(&self) -> bool {
        let (checkers, pinned) = self.calculate_checkers_and_pins(self.side_to_move());
        soft_assert!(self.checkers == checkers);
        soft_assert!(self.pinned() == pinned);
        #[cfg(not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "antouzai",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "tenjiku-mate",
            feature = "anki"
        )))]
        soft_assert!(crate::hand_rules::allows_ignored_check() || self.checkers.len() < 3);
        true
    }

    pub(super) fn move_number_is_valid(&self) -> bool {
        self.move_number > 0
    }

    /// Calculate checkers and pins for color.
    ///
    /// This return a pair of bitboards, `(checkers, pinned)`, where `checkers` is the bitboard
    /// of all the opponent's pieces that attack `color`'s King and `pinned` is the bitboard of
    /// all pieces (of any color) that block an opponent's slider from attacking `color`'s King,
    /// assuming there is only one such blocking piece.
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
    pub(super) fn calculate_checkers_and_pins(&self, color: Color) -> (BitBoard, BitBoard) {
        let (checkers, pinned) = self.calculate_native_checkers_and_pins(color);
        #[cfg(feature = "tenjiku-mate")]
        let mut checkers = checkers;
        #[cfg(feature = "tenjiku-mate")]
        if self.has(color, Piece::King) && self.has(!color, Piece::King) {
            let enemy_king = self.king(!color);
            if self.tenjiku_king_attacks(!color, enemy_king, self.king(color)) {
                checkers |= enemy_king.bitboard();
            }
        }
        (checkers, pinned)
    }

    /// The attack map before either King borrows movement.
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
    pub(super) fn calculate_native_checkers_and_pins(&self, color: Color) -> (BitBoard, BitBoard) {
        let mut checkers = BitBoard::EMPTY;
        let mut pinned = BitBoard::EMPTY;

        if !self.has(color, Piece::King) {
            return (checkers, pinned);
        }

        let our_king = self.king(color);
        let their_pieces = self.colors(!color);

        let bishops = self.pieces(Piece::Bishop) | self.pieces(Piece::PBishop);
        let rooks = self.pieces(Piece::Rook) | self.pieces(Piece::PRook);
        let lances = self.pieces(Piece::Lance);

        let bishop_attacks = bishop_pseudo_attacks(our_king) & bishops;
        let rook_attacks = rook_pseudo_attacks(our_king) & rooks;
        let lance_attacks = lance_pseudo_attacks(color, our_king) & lances;
        let their_slider_attackers = their_pieces & (bishop_attacks | rook_attacks | lance_attacks);

        let occupied = self.occupied();

        for attacker in their_slider_attackers {
            let between = get_between_rays(attacker, our_king) & occupied;
            match between.len() {
                0 => checkers |= attacker.bitboard(),
                1 => pinned |= between,
                _ => {}
            }
        }

        // Check non-sliders (including short-range of PRook and PBishop).
        // Note that the opponent King is tested separately!

        checkers |= pawn_attacks(color, our_king) & their_pieces & self.pieces(Piece::Pawn);
        checkers |= knight_attacks(color, our_king) & their_pieces & self.pieces(Piece::Knight);
        checkers |= silver_attacks(color, our_king) & their_pieces & self.pseudo_silvers();
        checkers |= gold_attacks(color, our_king) & their_pieces & self.pseudo_golds();
        if crate::hand_rules::allows_ignored_check() {
            checkers |= king_attacks(color, our_king) & their_pieces & self.pieces(Piece::King);
        }

        (checkers, pinned)
    }

    /// Return the blockers between two kings if a borrowed movement could reach
    /// the target king. Knight checks do not depend on blockers.
    #[cfg(feature = "tenjiku-mate")]
    pub(super) fn tenjiku_borrow_blockers(
        color: Color,
        king: Square,
        target: Square,
        occupied: BitBoard,
    ) -> Option<BitBoard> {
        if knight_attacks(color, king).has(target) {
            return Some(BitBoard::EMPTY);
        }
        if (rook_pseudo_attacks(king) | bishop_pseudo_attacks(king)).has(target) {
            return Some(get_between_rays(king, target) & occupied);
        }
        None
    }

    #[cfg(feature = "tenjiku-mate")]
    pub(super) fn tenjiku_king_attacks(&self, color: Color, king: Square, target: Square) -> bool {
        if king_attacks(color, king).has(target) {
            return true;
        }
        if !Self::tenjiku_borrow_blockers(color, king, target, self.occupied())
            .is_some_and(BitBoard::is_empty)
        {
            return false;
        }

        let (native_checkers, _) = self.calculate_native_checkers_and_pins(color);
        (native_checkers - self.pieces(Piece::King))
            .into_iter()
            .any(|checker| {
                super::movegen::native_piece_moves(
                    self.piece_on(checker).unwrap(),
                    color,
                    king,
                    self.occupied(),
                )
                .has(target)
            })
    }

    #[cfg(feature = "tenjiku-mate")]
    pub(super) fn tenjiku_king_moves(&self, color: Color, king: Square) -> BitBoard {
        debug_assert_eq!(color, self.side_to_move());
        let mut moves = king_attacks(color, king);
        // An opposing King contributes no movement beyond the native King steps.
        for checker in self.checkers - self.pieces(Piece::King) {
            let piece = self.piece_on(checker).unwrap();
            moves |= super::movegen::native_piece_moves(piece, color, king, self.occupied());
        }
        moves
    }

    /// Variant-aware checkers and pins calculation.
    ///
    /// In influence variants, each opponent piece's effective movement depends
    /// on adjacent friendly donor pieces. We compute the opponent's influence
    /// info and then check each effective movement type.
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
    pub(super) fn calculate_checkers_and_pins(&self, color: Color) -> (BitBoard, BitBoard) {
        self.calculate_checkers_and_pins_excluding(color, BitBoard::EMPTY)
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
    pub(super) fn calculate_checkers_and_pins_excluding(
        &self,
        color: Color,
        excluded_attackers: BitBoard,
    ) -> (BitBoard, BitBoard) {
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
            (
                self.candidate_checkers(color, excluded_attackers),
                BitBoard::EMPTY,
            )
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
            (
                self.candidate_checkers(color, excluded_attackers),
                self.candidate_pins(color, excluded_attackers),
            )
        }
    }

    /// Pieces (of either color) that alone block an enemy's effective slider
    /// movement toward `color`'s king, for the variants that track pins.
    ///
    /// A pinner must lie on a rook or bishop ray from the king with exactly
    /// one occupied square in between; it is a pinner when one of its
    /// effective movements reaches the king once that blocker is lifted.
    /// The pinner is at least two squares away, so only slider movement can
    /// do that.
    #[cfg(feature = "donor-category")]
    pub(crate) fn candidate_pins(&self, color: Color, excluded_attackers: BitBoard) -> BitBoard {
        use crate::variant_rules::effective_movements;

        let mut pinned = BitBoard::EMPTY;
        if !self.has(color, Piece::King) {
            return pinned;
        }
        let our_king = self.king(color);
        let their_color = !color;
        let occupied = self.occupied();
        let pinners = (rook_pseudo_attacks(our_king) | bishop_pseudo_attacks(our_king))
            & self.colors(their_color)
            & !excluded_attackers;
        for pinner in pinners {
            let between = get_between_rays(pinner, our_king) & occupied;
            if between.len() != 1 {
                continue;
            }
            if effective_movements(self, their_color, pinner)
                .pseudo_legals(their_color, pinner, occupied ^ between)
                .has(our_king)
            {
                pinned |= between;
            }
        }
        pinned
    }

    /// Checkers of `color`'s king in any piece-influence variant, without pins.
    ///
    /// Whatever movements a piece borrows, an attacker must sit on the first
    /// occupied square of one of the eight rays from the king (covering
    /// sliders and adjacent steps) or on a knight square, so only those few
    /// candidates need their effective movements resolved; rebuilding the
    /// whole influence map is unnecessary.
    #[cfg(feature = "donor-category")]
    pub(crate) fn candidate_checkers(
        &self,
        color: Color,
        excluded_attackers: BitBoard,
    ) -> BitBoard {
        use crate::variant_rules::effective_movements;

        let mut checkers = BitBoard::EMPTY;
        if !self.has(color, Piece::King) {
            return checkers;
        }
        let our_king = self.king(color);
        let their_color = !color;
        let occupied = self.occupied();
        let candidates = (get_rook_moves(color, our_king, occupied)
            | get_bishop_moves(color, our_king, occupied)
            | knight_attacks(color, our_king))
            & self.colors(their_color)
            & !excluded_attackers;
        for attacker in candidates {
            let movements = effective_movements(self, their_color, attacker);
            if movements
                .pseudo_legals(their_color, attacker, occupied)
                .has(our_king)
            {
                checkers |= attacker.bitboard();
            }
        }
        checkers
    }

    /// Reference checkers and pins computed from the full movement-influence
    /// map of the opponent.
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
    #[allow(dead_code)]
    pub(crate) fn calculate_checkers_and_pins_by_influence(
        &self,
        color: Color,
        excluded_attackers: BitBoard,
    ) -> (BitBoard, BitBoard) {
        use crate::variant_rules::{
            MovementInfluence, is_slider_movement, pseudo_legals_for, slider_pseudo_attacks,
        };

        let mut checkers = BitBoard::EMPTY;
        // `pinned` stays empty for the neko variants (see the pin branch below).
        #[cfg_attr(
            any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            ),
            allow(unused_mut)
        )]
        let mut pinned = BitBoard::EMPTY;

        if !self.has(color, Piece::King) {
            return (checkers, pinned);
        }

        let our_king = self.king(color);
        let their_color = !color;
        let their_pieces = self.colors(their_color);
        let occupied = self.occupied();

        let influence = MovementInfluence::compute(self, their_color);

        // For each piece type that could be the effective movement:
        // find all opponent pieces moving as that type and check for attacks on our king.
        for &eff_piece in &Piece::ALL {
            // Collect all opponent pieces effectively moving as `eff_piece`:
            //   - pieces of type `eff_piece` with native movement
            //   - any piece influenced by `eff_piece`
            #[cfg(feature = "tenjiku")]
            let native_of_type = self.colored_pieces(their_color, eff_piece);
            #[cfg(not(feature = "tenjiku"))]
            let native_of_type =
                self.colored_pieces(their_color, eff_piece) & !influence.has_influence;
            let influenced_by_type = influence.influenced_by[eff_piece as usize];
            let movers =
                ((native_of_type | influenced_by_type) & their_pieces) & !excluded_attackers;

            if movers.is_empty() {
                continue;
            }

            if is_slider_movement(eff_piece) {
                // Slider: check rays from king to these pieces
                let pseudo = slider_pseudo_attacks(eff_piece, color, our_king);
                let candidates = pseudo & movers;
                for attacker in candidates {
                    let between = get_between_rays(attacker, our_king) & occupied;
                    match between.len() {
                        0 => checkers |= attacker.bitboard(),
                        // The neko run-reflection variants do not use pins: moving a
                        // blocker can re-segment a run and dissolve the pinning ray,
                        // so a blanket king-safety filter decides legality instead.
                        #[cfg(not(any(
                            feature = "neko",
                            feature = "nekoneko",
                            feature = "yokoneko",
                            feature = "yokonekoneko",
                            feature = "tenkyo",
                            feature = "tenjiku",
                            feature = "anki"
                        )))]
                        1 => pinned |= between,
                        _ => {}
                    }
                }

                // For PRook/PBishop, also check short-range component
                if eff_piece == Piece::PRook {
                    checkers |= silver_attacks(color, our_king) & movers;
                } else if eff_piece == Piece::PBishop {
                    checkers |= gold_attacks(color, our_king) & movers;
                }
            } else {
                // Non-slider: reverse-attack from king
                let reverse = pseudo_legals_for(eff_piece, color, our_king, occupied);
                checkers |= reverse & movers;
            }
        }

        (checkers, pinned)
    }
}
