#[cfg(any(feature = "nitesashishogi", feature = "volleyball", feature = "kokose"))]
mod rules {
    use super::super::*;

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TurnState {
        phase: u8,
        #[serde(default, skip_serializing_if = "no_spent")]
        spent: [Option<[u16; 2]>; 2],
    }

    fn no_spent(spent: &[Option<[u16; 2]>; 2]) -> bool {
        *spent == [None; 2]
    }

    impl PositionState for TurnState {
        fn hash_bytes(&self, add: &mut impl FnMut(u8)) {
            add(self.phase);
            // The spent squares are a set: moving A then B or B then A must
            // give the same key, so that the table shares the transposition.
            let mut spent = self.spent;
            if let [Some(a), Some(b)] = spent
                && b < a
            {
                spent = [Some(b), Some(a)];
            }
            for at in spent.iter().flatten() {
                add(at[0] as u8);
                add(at[1] as u8);
            }
        }
    }

    const PIECES: &[PieceDef] = SHO_PIECES.split_at(14).0;

    macro_rules! multi_turn {
        ($name:ident, $feature:literal, $id:literal, $schedule:expr, $distinct:literal, $kokose:literal) => {
            #[cfg(feature = $feature)]
            #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
            pub struct $name;

            #[cfg(feature = $feature)]
            impl CaptureRoyalRule for $name {
                type Geometry = Rect<9, 9>;
                type State = TurnState;
                type Hands = Hands<14>;
                type Placement = ClassicalPiece;
                atom_tables!(9, 9, true);
                const ID: u32 = $id;
                const PIECES: &'static [PieceDef] = PIECES;
                const INVENTORY: &'static [usize] = &[9, 2, 2, 2, 1, 1, 2, 1];
                const CACHE_ROYALS: bool = true;
                const PREPARE_STEP_SOURCES: bool = $kokose;
                const PROMOTION_RANKS: usize = 3;

                fn file_limit(piece: PieceId) -> usize {
                    usize::from(piece == PieceId(0))
                }

                fn capture_return(piece: PieceId) -> Option<PieceId> {
                    Some(PieceId(Self::PIECES[piece.0 as usize].base as u16))
                }

                fn initial() -> Vec<ClassicalPiece> {
                    standard_initial(9, false)
                }

                fn validate_position(position: &Position<Self>) -> Result<(), String> {
                    let state = &position.state;
                    if Self::TURN_SCHEDULE.get(state.phase as usize) != Some(&position.side) {
                        return Err("turn phase does not match sideToMove".into());
                    }
                    let expected = if Self::DISTINCT_MOVERS {
                        state.phase as usize % 3
                    } else {
                        0
                    };
                    for (index, at) in state.spent.iter().enumerate() {
                        if (index < expected) != at.is_some() {
                            return Err("spent squares do not match the turn phase".into());
                        }
                        if let Some(at) = at {
                            if state.spent[..index].contains(&Some(*at)) {
                                return Err("duplicate spent square".into());
                            }
                            if !position.cells[Position::<Self>::index(*at)?]
                                .is_some_and(|cell| cell.color == position.side)
                            {
                                return Err(
                                    "spent square must contain a piece of the side to move".into(),
                                );
                            }
                        }
                    }
                    Ok(())
                }
            }

            #[cfg(feature = $feature)]
            impl ClassicalRule for $name {
                const NAME: &'static str = $feature;
                const CHECK: bool = $kokose;
                const KOKOSE: bool = $kokose;
                const STALEMATE: bool = false;
                const NO_MOVE_LOSES: bool = !$kokose;
                const ONLY_KINGS: bool = false;
                const FORCED: bool = false;
                const LION: bool = false;
                const UCHIFU: Option<PieceId> = if $kokose { Some(PieceId(0)) } else { None };
                const BITBOARD_MOVEGEN: bool = true;
                const SORTED_MOVES: bool = true;
                const UNRESTRICTED_CHECK_ATTACKS: bool = $kokose;
                const TURN_SCHEDULE: &'static [u8] = $schedule;
                const DISTINCT_MOVERS: bool = $distinct;

                fn droppable(piece: PieceId) -> bool {
                    piece != PieceId(7) && Self::capture_return(piece) == Some(piece)
                }

                fn turn_phase(state: &TurnState) -> usize {
                    state.phase as usize
                }

                fn spent_squares(state: &TurnState) -> [Option<[u16; 2]>; 2] {
                    state.spent
                }

                fn advance_turn(state: &mut TurnState, side: u8, to: [u16; 2]) -> u8 {
                    let next = (state.phase as usize + 1) % Self::TURN_SCHEDULE.len();
                    let next_side = Self::TURN_SCHEDULE[next];
                    if Self::DISTINCT_MOVERS {
                        if side == next_side {
                            state.spent[state.phase as usize % 3] = Some(to);
                        } else {
                            state.spent = [None; 2];
                        }
                    }
                    state.phase = next as u8;
                    next_side
                }

                fn continuation(
                    _: PieceId,
                    _: (isize, isize),
                ) -> Option<&'static [(isize, isize)]> {
                    None
                }
            }
        };
    }

    multi_turn!(
        NitesashiShogi,
        "nitesashishogi",
        25,
        &[0, 1, 1, 0],
        false,
        false
    );
    multi_turn!(
        Volleyball,
        "volleyball",
        75,
        &[0, 0, 0, 1, 1, 1],
        true,
        false
    );
    multi_turn!(Kokose, "kokose", 160, &[0, 0, 0, 1, 1, 1], false, true);
}

#[cfg(any(feature = "nitesashishogi", feature = "volleyball", feature = "kokose"))]
pub use rules::*;
