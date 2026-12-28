//! 五里霧中将棋 (Gorimuchu shogi, Shogitter ID 178): ordinary shogi in which a
//! player sees only their own pieces and the squares those pieces reach.
//!
//! [`Gorimuchu`] is the complete-information rule: what the server that knows
//! both sides plays and judges. Pieces are dropped on seen squares only, a king
//! may be left in check, and the game ends when a king is captured or mated.
//! Capturing takes precedence: while the winner's own king is attacked, a mate
//! does not end the game.
//!
//! A player is not given a position but the views seen so far. [`FogPlayer`]
//! turns them into positions it holds possible and searches those.
use super::*;

mod belief;
mod board;
mod game;
mod net;
mod policy;
mod record;
mod search;
mod session;
#[cfg(test)]
mod tests;

pub use belief::Belief;
pub use board::View;
pub use game::{BeliefQuality, FogChoice, FogDecision, FogGame, FogMove, FogPlayer, random_choice};
pub use policy::{Policy, PolicyFit, PolicyTrainer};
pub use record::{FogRecord, FogSample};
pub use search::{FogParams, Handcrafted, Limits};
pub use session::{FogSession, view_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gorimuchu;

impl CaptureRoyalRule for Gorimuchu {
    type Geometry = Rect<9, 9>;
    type State = ClassicalState;
    type Hands = Hands<14>;
    type Placement = ClassicalPiece;
    atom_tables!(9, 9, true);
    const ID: u32 = 178;
    const PIECES: &'static [PieceDef] = compact::PIECES;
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

impl ClassicalRule for Gorimuchu {
    const NAME: &'static str = "gorimuchu";
    const CHECK: bool = false;
    const CHECKMATE: bool = true;
    const STALEMATE: bool = false;
    const ONLY_KINGS: bool = false;
    const FORCED: bool = false;
    const LION: bool = false;
    const UCHIFU: Option<PieceId> = Some(PieceId(0));
    const ROYAL_CAPTURE_PRIORITY: bool = true;
    const BITBOARD_MOVEGEN: bool = true;
    /// An empty square is seen exactly when a friendly piece reaches it.
    const SEEN_DROPS: bool = true;

    fn droppable(piece: PieceId) -> bool {
        piece != PieceId(7) && Self::capture_return(piece) == Some(piece)
    }

    fn continuation(_: PieceId, _: (isize, isize)) -> Option<&'static [(isize, isize)]> {
        None
    }
}
