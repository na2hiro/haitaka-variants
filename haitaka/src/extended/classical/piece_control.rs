use super::*;

const KING: PieceId = PieceId(7);
const PAWN: PieceId = PieceId(0);

#[cfg(feature = "all-in")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AllInState {
    // An unpromoted move to an empty square is the only move that can
    // be undone in one action with both reserves unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    forbid_return: Option<[[u16; 2]; 2]>,
}

#[cfg(feature = "all-in")]
impl PositionState for AllInState {
    fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
        if let Some([from, to]) = self.forbid_return {
            from.into_iter().chain(to).for_each(|n| add(n as u8));
        }
    }
}

#[cfg(feature = "all-in")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AllIn;

#[cfg(feature = "all-in")]
impl CaptureRoyalRule for AllIn {
    type Geometry = Rect<9, 9>;
    type State = AllInState;
    type Hands = Hands<14>;
    type Placement = ClassicalPiece;
    atom_tables!(9, 9, true);
    const ID: u32 = 161;
    const PIECES: &'static [PieceDef] = SHO_PIECES.split_at(14).0;
    const INVENTORY: &'static [usize] = &[9, 2, 2, 2, 1, 1, 2, 1];
    const CACHE_ROYALS: bool = true;
    const PREPARE_STEP_SOURCES: bool = true;
    const PROMOTION_RANKS: usize = 3;

    fn file_limit(piece: PieceId) -> usize {
        usize::from(piece == PAWN)
    }

    fn capture_return(piece: PieceId) -> Option<PieceId> {
        Some(PieceId(Self::PIECES[piece.0 as usize].base as u16))
    }

    fn initial() -> Vec<ClassicalPiece> {
        standard_initial(9, false)
    }

    fn validate_position(position: &Position<Self>) -> Result<(), String> {
        if let Some([from, to]) = position.state.forbid_return {
            let (from, to) = (Position::<Self>::index(from)?, Position::<Self>::index(to)?);
            if position.cells[from].is_none() || position.cells[to].is_some() {
                return Err("forbidReturn must go from an occupied to an empty square".into());
            }
        }
        Ok(())
    }
}

#[cfg(feature = "all-in")]
impl ClassicalRule for AllIn {
    const NAME: &'static str = "all-in";
    const CHECK: bool = true;
    const ALL_IN: bool = true;
    const STALEMATE: bool = false;
    const ONLY_KINGS: bool = false;
    const FORCED: bool = false;
    const LION: bool = false;
    const UCHIFU: Option<PieceId> = Some(PAWN);
    const BITBOARD_MOVEGEN: bool = true;
    const UNRESTRICTED_CHECK_ATTACKS: bool = true;

    fn droppable(piece: PieceId) -> bool {
        piece != KING && Self::capture_return(piece) == Some(piece)
    }

    fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        None
    }

    fn forbidden_return(state: &Self::State) -> Option<[[u16; 2]; 2]> {
        state.forbid_return
    }

    fn set_forbidden_return(state: &mut Self::State, mv: Option<[[u16; 2]; 2]>) {
        state.forbid_return = mv;
    }
}

impl<R: ClassicalRule> Position<R> {
    pub(super) fn active_color(&self) -> u8 {
        if R::KOKOSE {
            (R::turn_phase(&self.state) % 2) as u8
        } else {
            self.side
        }
    }

    pub(super) fn control_safety(&self, color: u8) -> Safety<R> {
        let in_check = self.classical_attacked(color);
        let pins = if in_check {
            <R::Geometry as BoardGeometry>::Bits::EMPTY
        } else if R::ALL_IN {
            let enemies = self.occupied[(color ^ 1) as usize];
            // Either army can move the sole blocker on a ray to the king.
            R::atoms().unwrap().pin_candidates(
                enemies,
                self.occupied[color as usize].union(enemies),
                self.kinds[usize::from(KING.0) * 2 + usize::from(color)],
                |at| self.cells[at].unwrap().piece,
                color ^ 1,
            )
        } else {
            self.classical_pin_candidates(color)
        };
        Some((in_check, pins))
    }

    fn control_legal_without_copy(
        &self,
        mv: ClassicalMove<R>,
        color: u8,
        safety: Safety<R>,
    ) -> Option<bool> {
        let (in_check, pins) = safety?;
        if in_check {
            return None;
        }
        let (from, to, placed) = match mv {
            ClassicalMove::Move {
                from,
                path,
                promotion,
                ..
            } => {
                let from = Self::idx(from);
                let mut mover = self.cells[from].unwrap();
                if pins.contains(from) || (mover.color == color && Self::def(mover).royal) {
                    return None;
                }
                if promotion {
                    mover.piece = Self::promoted_piece(mover, None);
                }
                (Some(from), Self::idx(path[0]), mover)
            }
            ClassicalMove::Drop { piece, to, .. } if Some(piece.id) != R::UCHIFU => (
                None,
                Self::idx(to),
                Cell {
                    piece: piece.id,
                    color: mv.drop_color(color),
                },
            ),
            _ => return None,
        };
        let atoms = R::atoms().unwrap();
        if R::ALL_IN && placed.color != color {
            let kings = self.kinds[usize::from(KING.0) * 2 + usize::from(color)].without(to);
            if kings != <R::Geometry as BoardGeometry>::Bits::EMPTY {
                let mut occupied = self.occupied[0].union(self.occupied[1]).with(to);
                if let Some(from) = from {
                    occupied.remove(from);
                }
                if atoms
                    .attacks(placed.piece, placed.color, to, occupied)
                    .intersection(kings)
                    != <R::Geometry as BoardGeometry>::Bits::EMPTY
                {
                    return Some(false);
                }
            }
        }
        if self.dead_destination(to, placed) {
            return Some(false);
        }
        if atoms.file_limit[placed.piece.0 as usize] != 0 {
            let file = R::file_index(to);
            let mut pawns = self.kinds[usize::from(PAWN.0) * 2 + usize::from(placed.color)];
            if let Some(from) = from {
                pawns.remove(from);
            }
            if pawns.intersection(atoms.file_mask(file))
                != <R::Geometry as BoardGeometry>::Bits::EMPTY
            {
                return Some(false);
            }
        }
        Some(true)
    }

    pub(super) fn control_move_legal(
        &self,
        mv: ClassicalMove<R>,
        safety: Safety<R>,
        scratch: &mut Scratch<R>,
        stop: &mut dyn FnMut() -> bool,
    ) -> Option<bool> {
        if R::ALL_IN
            && let ClassicalMove::Move {
                from,
                path,
                promotion: false,
                ..
            } = mv
            && R::forbidden_return(&self.state) == Some([from, path[0]])
        {
            return Some(false);
        }
        let color = self.active_color();
        let fast = self.control_legal_without_copy(mv, color, safety);
        if !cfg!(test)
            && let Some(legal) = fast
        {
            return Some(legal);
        }
        let to = Self::idx(mv.destination());
        let next = scratch.board.get_or_insert_with(|| self.clone());
        next.classical_place(self, mv);
        let placed = next.cells[to].unwrap();
        let legal = !next.dead_destination(to, placed)
            && next.classical_file_allowed(to)
            && !next.classical_attacked(color);
        let pawn_check = legal
            && matches!(mv, ClassicalMove::Drop { piece, .. } if Some(piece.id) == R::UCHIFU)
            && next.classical_attacked(color ^ 1);
        next.classical_unplace(self, mv);
        debug_assert!(fast.is_none_or(|fast| fast == legal && !pawn_check));
        if pawn_check {
            return self.classical_apply(mv).classical_has_check_escape(stop);
        }
        Some(legal)
    }
}

#[cfg(all(test, any(feature = "kokose", feature = "all-in")))]
mod tests;
