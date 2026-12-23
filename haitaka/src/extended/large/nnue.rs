//! The small net of the large rules: the classical features, updated from the
//! squares each completed turn changed (its hops, igui, fly-overs and burns).
use super::*;
use crate::extended::classical::nnue::{FeatureGame, FeatureLayout, Network, search_game};
use crate::extended::search::SearchResult;

impl FeatureGame for LargeGame {
    type Rule = LargeRule;
    fn position(&self) -> &Pos {
        &self.position
    }
    fn decided_score(&self) -> Option<i32> {
        None
    }
    fn push_changes(
        &mut self,
        _layout: &FeatureLayout<LargeRule>,
        mv: LargeMove,
        change: &mut impl FnMut(usize, u16, bool),
    ) {
        self.push(mv);
        // The undo record keeps each changed square once, with its old piece.
        for &(square, old) in self.undo.last().unwrap().squares.iter() {
            let new = self.position.cells[square];
            FeatureLayout::<LargeRule>::square_changed(square, old, new, change);
        }
    }
}

impl LargeGame {
    pub fn search_with_nnue<N: Network<LargeRule>>(
        &mut self,
        max_depth: u8,
        timeout_ms: u32,
        node_budget: u32,
        model: &N,
    ) -> Result<SearchResult<LargeMove>, String> {
        search_game(self, max_depth, timeout_ms, node_budget, model)
    }
}
