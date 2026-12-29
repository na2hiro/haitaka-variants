//! The small net of the large rules: the classical features, updated from the
//! squares each completed turn changed (its hops, igui, fly-overs and burns).
use super::*;
use crate::extended::classical::nnue::{FeatureGame, FeatureLayout, Network, search_game};
use crate::extended::search::SearchResult;

/// For each piece, the entry with its ID and no promotion origin. The origin
/// only records where a promoted piece came from: movement, value and further
/// promotion are those of the ID.
pub(in crate::extended) const ORIGINLESS: [u16; PIECES.len()] = {
    let mut kinds = [0; PIECES.len()];
    let mut i = 0;
    while i < PIECES.len() {
        let mut kind = 0;
        while ORIGINS[kind].is_some() || !same(PIECES[kind].id, PIECES[i].id) {
            kind += 1;
        }
        kinds[i] = kind as u16;
        i += 1;
    }
    kinds
};
/// The entries without an origin come first.
pub(in crate::extended) const ORIGINLESS_KINDS: usize = {
    let mut n = 0;
    while n < PIECES.len() && ORIGINS[n].is_none() {
        n += 1;
    }
    let mut i = 0;
    while i < PIECES.len() {
        assert!((ORIGINLESS[i] as usize) < n);
        i += 1;
    }
    n
};
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    i == a.len() && i == b.len()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of a position add up to its handcrafted evaluation.
    #[test]
    fn handcrafted_rows_add_up_to_the_evaluation() {
        let layout = FeatureLayout::<LargeRule>::new().unwrap();
        let values = layout.handcrafted();
        let mut game = LargeGame::parse(&compiled::start_position_json()).unwrap();
        let mut random = 1u64;
        let mut unequal = 0;
        for _ in 0..200 {
            let position = game.position();
            let sum: i32 = layout
                .rows(position, position.side)
                .map(|row| values[usize::from(row)])
                .sum();
            assert_eq!(sum, position.evaluate());
            unequal += usize::from(sum.abs() > 300);
            let moves = game.moves();
            if moves.is_empty() {
                break;
            }
            // Prefer captures, so that royals leave the board too.
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let pick = (random >> 33) as usize;
            let captures: Vec<_> = moves
                .iter()
                .copied()
                .filter(|&mv| SearchGame::capture_value(&game, mv) != 0)
                .collect();
            let from = if captures.is_empty() {
                &moves
            } else {
                &captures
            };
            game.play(from[pick % from.len()]).unwrap();
        }
        assert!(unequal > 0);
    }

    /// Sharing features must not hide a difference the search can see.
    #[test]
    fn pieces_sharing_features_play_alike() {
        for (i, def) in PIECES.iter().enumerate() {
            let kind = usize::from(ORIGINLESS[i]);
            let shared = &PIECES[kind];
            assert_eq!(
                (def.id, def.value, def.royal, def.dead_ranks, def.promotion),
                (
                    shared.id,
                    shared.value,
                    shared.royal,
                    shared.dead_ranks,
                    shared.promotion
                )
            );
            assert_eq!(movement(i), movement(kind));
        }
        let shared = PIECES.len() - ORIGINLESS_KINDS;
        assert_eq!(
            shared,
            match RULE_ID {
                61 => 21,
                63 => 51,
                _ => 0,
            }
        );
    }

    fn movement(i: usize) -> String {
        let m = &MOVEMENT[i];
        let list = |ps: &[Primitive]| {
            ps.iter()
                .map(|p| {
                    let occupied: Vec<_> = p.occupied.iter().map(|r| (r.delta, r.kind)).collect();
                    format!("{:?}", (p.delta, p.kind, p.limit, p.skip, p.next, occupied))
                })
                .collect::<Vec<_>>()
        };
        format!(
            "{:?}",
            (
                list(m.root),
                m.states.iter().map(|s| list(s)).collect::<Vec<_>>(),
                m.exceptions,
                m.stop_capture,
                m.no_stop,
                m.file_limit
            )
        )
    }
}
