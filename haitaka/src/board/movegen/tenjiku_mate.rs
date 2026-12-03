use super::*;

impl Board {
    pub(super) fn tenjiku_king_can_discover_check(&self, color: Color, from: Square) -> bool {
        if !self.has(!color, Piece::King) {
            return false;
        }
        let enemy_king = self.king(!color);
        // Native king safety rejects adjacency. A king move can grant the
        // enemy borrowed movement only by uncovering one of our sliders.
        (rook_pseudo_attacks(enemy_king) | bishop_pseudo_attacks(enemy_king)).has(from)
            && (get_between_rays(enemy_king, from) & self.occupied()).is_empty()
            && self.calculate_native_checkers_and_pins(!color).1.has(from)
    }

    pub(super) fn tenjiku_king_destination_safe(
        &self,
        color: Color,
        from: Square,
        to: Square,
    ) -> bool {
        if !self.has(!color, Piece::King) {
            return true;
        }
        let enemy_king = self.king(!color);
        let occupied = self.occupied() - from.bitboard();
        if !Self::tenjiku_borrow_blockers(!color, enemy_king, to, occupied)
            .is_some_and(BitBoard::is_empty)
        {
            return true;
        }
        let (child, _, _) = self.variant_placement_after(Move::BoardMove {
            from,
            to,
            promotion: false,
        });
        !child.tenjiku_king_attacks(!color, enemy_king, to)
    }

    /// Origins that could clear a borrowed attack between stationary kings.
    /// A full mask also means the attack is already unobstructed before a drop.
    pub(super) fn tenjiku_countercheck_sources(&self) -> BitBoard {
        let color = self.side_to_move();
        if !self.has(color, Piece::King) || !self.has(!color, Piece::King) {
            return BitBoard::EMPTY;
        }
        // A move can remove at most its own origin from the line between the
        // kings. A capture keeps the destination occupied.
        match Self::tenjiku_borrow_blockers(
            !color,
            self.king(!color),
            self.king(color),
            self.occupied(),
        ) {
            Some(blockers) if blockers.is_empty() => BitBoard::FULL,
            Some(blockers) if blockers.len() == 1 => blockers,
            _ => BitBoard::EMPTY,
        }
    }

    /// On a clear countercheck line, the same reverse attack map says both
    /// where our drop would check and whether the borrowed piece reaches us.
    pub(super) fn tenjiku_safe_drop_targets(
        &self,
        color: Color,
        piece: Piece,
        targets: BitBoard,
    ) -> BitBoard {
        let enemy_king = self.king(!color);
        let our_king = self.king(color);
        let attacks = native_piece_moves(piece, !color, enemy_king, self.occupied());
        if attacks.has(our_king) {
            // A drop between the kings blocks the borrowed attack itself.
            targets - (attacks - get_between_rays(enemy_king, our_king))
        } else {
            targets
        }
    }

    pub(super) fn tenjiku_emit_safe<F: FnMut(PieceMoves) -> bool>(
        &self,
        moves: PieceMoves,
        countercheck_sources: BitBoard,
        listener: &mut F,
    ) -> bool {
        let piece = match moves {
            PieceMoves::BoardMoves { piece, from, .. }
                if piece != Piece::King && countercheck_sources.has(from) =>
            {
                piece
            }
            PieceMoves::Drops { color, piece, to } if countercheck_sources == BitBoard::FULL => {
                let to = self.tenjiku_safe_drop_targets(color, piece, to);
                return !to.is_empty() && listener(PieceMoves::Drops { color, piece, to });
            }
            _ => return listener(moves),
        };
        // The native evasion and pin masks already guarantee safety from
        // ordinary attacks. Only check the enemy king after making the move.
        let color = self.side_to_move();
        let king = self.king(color);
        let enemy_king = self.king(!color);
        for mv in moves {
            let (child, _, _) = self.variant_placement_after(mv);
            if !child.tenjiku_king_attacks(!color, enemy_king, king)
                && listener(Self::variant_singleton_piece_moves(mv, color, piece))
            {
                return true;
            }
        }
        false
    }

    /// In legal Tenjiku positions a checking move uses native attacks: the
    /// mover's King has no borrowed movement after the move.
    pub(super) fn generate_tenjiku_checks(
        &self,
        them: Color,
        listener: &mut impl FnMut(PieceMoves) -> bool,
    ) -> bool {
        let king = self.king(them);
        let occupied = self.occupied();
        let attacks =
            Piece::ALL.map(|piece| native_piece_moves(piece, them, king, BitBoard::EMPTY));
        let (_, discovery_sources) = self.calculate_native_checkers_and_pins(them);

        self.generate_moves(|moves| match moves {
            PieceMoves::Drops { color, piece, to } => {
                let to = to & native_piece_moves(piece, them, king, occupied);
                !to.is_empty() && listener(PieceMoves::Drops { color, piece, to })
            }
            PieceMoves::BoardMoves {
                color,
                piece,
                from,
                mut to,
                prom_status,
            } => {
                let can_discover = discovery_sources.has(from);
                if !can_discover {
                    to &= attacks[piece as usize] | attacks[piece.promote() as usize];
                }
                let candidates = PieceMoves::BoardMoves {
                    color,
                    piece,
                    from,
                    to,
                    prom_status,
                };
                for mv in candidates {
                    let Move::BoardMove { to, promotion, .. } = mv else {
                        unreachable!();
                    };
                    let moved_piece = if promotion { piece.promote() } else { piece };
                    let direct_check =
                        native_piece_moves(moved_piece, color, to, occupied - from.bitboard())
                            .has(king);
                    let gives_check = direct_check
                        || (can_discover && {
                            let (child, _, _) = self.variant_placement_after(mv);
                            !child.calculate_native_checkers_and_pins(them).0.is_empty()
                        });
                    if gives_check
                        && listener(Self::variant_singleton_piece_moves(mv, color, piece))
                    {
                        return true;
                    }
                }
                false
            }
        })
    }
}
