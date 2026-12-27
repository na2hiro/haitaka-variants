//! Random shogi (ランダム将棋): the player names a piece, and it lands on a
//! uniformly random square of its reach that holds no friendly piece. A drop
//! names only the piece kind. Capturing the king wins; there is no check rule.
//!
//! The JSON protocol keeps ordinary moves, one per possible outcome. A search
//! result stands for the choice (source or drop kind, and the wish to
//! promote): play one of [`ClassicalGame::realizations`] of it.
use super::*;

mod board;
mod net;
mod search;
#[cfg(test)]
mod tests;

pub(super) use super::compact::Board;
pub(super) use super::compact_net::NetworkEval;
pub(super) use net::initial_rows;
pub use net::network_choice_values;
pub(super) use search::search;
pub use search::{
    Evaluator, Handcrafted, RandomParams, choice_values, random_params, set_random_params,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RandomShogi;

impl CaptureRoyalRule for RandomShogi {
    type Geometry = Rect<9, 9>;
    type State = ClassicalState;
    type Hands = Hands<14>;
    type Placement = ClassicalPiece;
    atom_tables!(9, 9);
    const ID: u32 = 107;
    const PIECES: &'static [PieceDef] = SHO_PIECES.split_at(14).0;
    const INVENTORY: &'static [usize] = &[9, 2, 2, 2, 1, 1, 2, 1];
    const CACHE_ROYALS: bool = true;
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
}

impl ClassicalRule for RandomShogi {
    const NAME: &'static str = "random-shogi";
    const CHECK: bool = false;
    const STALEMATE: bool = false;
    const ONLY_KINGS: bool = false;
    const FORCED: bool = false;
    const LION: bool = false;
    const UCHIFU: Option<PieceId> = None;
    const BITBOARD_MOVEGEN: bool = true;
    const RANDOM_DESTINATION: bool = true;

    fn droppable(piece: PieceId) -> bool {
        piece != PieceId(7) && Self::capture_return(piece) == Some(piece)
    }

    fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        None
    }
}

impl<R: ClassicalRule> ClassicalGame<R> {
    /// The equally likely moves that playing `choice` can turn into.
    pub fn realizations(&self, choice: ClassicalMove<R>) -> Vec<ClassicalMove<R>> {
        let legal = self.moves();
        match choice {
            ClassicalMove::Move {
                from, promotion, ..
            } => {
                let same = |mv: &ClassicalMove<R>, wish: bool| {
                    matches!(mv, ClassicalMove::Move { from: f, promotion: p, .. }
                        if *f == from && *p == wish)
                };
                // A promotion happens where the wish allows it or where the
                // unpromoted piece could never move again.
                let mut out: Vec<_> = legal
                    .iter()
                    .copied()
                    .filter(|mv| same(mv, promotion))
                    .collect();
                for &mv in legal.iter().filter(|mv| same(mv, !promotion)) {
                    if !out.iter().any(|m| m.destination() == mv.destination()) {
                        out.push(mv);
                    }
                }
                out
            }
            ClassicalMove::Drop { piece, .. } => legal
                .into_iter()
                .filter(|mv| matches!(mv, ClassicalMove::Drop { piece: p, .. } if *p == piece))
                .collect(),
            _ => vec![choice],
        }
    }
}
