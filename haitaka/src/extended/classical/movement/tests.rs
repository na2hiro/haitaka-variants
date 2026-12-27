use super::*;
use crate::extended::classical::compiled::{CompiledGame, Selected};

fn game(pieces: &[([u16; 2], &str, u8)], hands: &[(&str, u16)]) -> CompiledGame {
    CompiledGame::root(
        Position::from_wire(&WirePosition {
            side_to_move: 0,
            pieces: pieces
                .iter()
                .map(|&(at, piece, color)| ClassicalPiece::make(at, piece, color, None))
                .collect(),
            hands: [
                hands.iter().map(|&(id, n)| (id.into(), n)).collect(),
                Default::default(),
            ],
            state: Default::default(),
        })
        .unwrap(),
    )
}

fn can_move(game: &CompiledGame, from: [u16; 2], to: [u16; 2]) -> bool {
    game.moves().iter().any(|mv| {
        matches!(mv, ClassicalMove::Move { from: source, path, .. }
            if *source == from && path[..] == [to])
    })
}

#[test]
fn initial_position_can_search_and_replay() {
    let mut game: ClassicalGame<Selected> = CompiledGame::start();
    let initial = game.to_json();
    let hash = game.position_hash();
    let mv = game.search(2, 10_000, 1000).unwrap().best_move.unwrap();
    assert_eq!(game.position_hash(), hash);
    assert_eq!(game.to_json(), initial);
    game.play(mv).unwrap();
    assert_eq!(
        CompiledGame::parse(&game.to_json())
            .unwrap()
            .position_hash(),
        game.position_hash()
    );
}

#[cfg(any(feature = "madrasi", feature = "kanashibari"))]
#[test]
fn frozen_pieces_still_freeze_and_species_are_exact() {
    let g = game(
        &[
            ([9, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([5, 5], "aa", 0),
            ([5, 4], "aa", 1),
            ([4, 4], "ai", 0),
            ([4, 3], "aa", 1),
            ([6, 5], "ae", 0),
            ([6, 4], "aa", 1),
        ],
        &[],
    );
    assert!(!can_move(&g, [5, 5], [5, 4]));
    assert_eq!(
        can_move(&g, [4, 4], [3, 4]),
        Selected::FREEZE == Freeze::SameKind
    );
    assert_eq!(
        can_move(&g, [6, 5], [7, 5]),
        Selected::FREEZE == Freeze::SameKind
    );
}

#[cfg(feature = "cylinder")]
#[test]
fn wrapped_rook_stops_at_first_blocker_in_travel_order() {
    let g = game(
        &[
            ([9, 9], "ah", 0),
            ([4, 1], "ah", 1),
            ([2, 5], "ag", 0),
            ([3, 5], "aa", 0),
            ([8, 5], "aa", 1),
        ],
        &[],
    );
    assert!(can_move(&g, [2, 5], [9, 5]));
    assert!(can_move(&g, [2, 5], [8, 5]));
    assert!(!can_move(&g, [2, 5], [7, 5]));
}

#[cfg(feature = "reflect")]
#[test]
fn reflected_ray_reaches_the_royal_until_blocked_before_the_bounce() {
    for blocked in [false, true] {
        let mut pieces = vec![([9, 9], "ah", 0), ([2, 2], "ah", 1), ([2, 4], "af", 0)];
        if blocked {
            pieces.extend([([1, 3], "aa", 0), ([3, 5], "aa", 0)]);
        }
        let g = game(&pieces, &[]);
        assert_eq!(g.current().classical_attacked(1), !blocked);
        assert_eq!(can_move(&g, [2, 4], [2, 2]), !blocked);
    }
}

#[cfg(feature = "donut")]
#[test]
fn vertical_wrap_uses_the_eleven_rank_board() {
    let g = game(
        &[
            ([9, 9], "ah", 0),
            ([4, 1], "ah", 1),
            ([5, 2], "ag", 0),
            ([5, 3], "aa", 0),
            ([5, 10], "aa", 1),
        ],
        &[],
    );
    assert_eq!(<Selected as CaptureRoyalRule>::Geometry::HEIGHT, 11);
    assert!(can_move(&g, [5, 2], [5, 11]));
    assert!(can_move(&g, [5, 2], [5, 10]));
    assert!(!can_move(&g, [5, 2], [5, 9]));
}

#[cfg(feature = "diamond")]
#[test]
fn occupied_knight_destination_adds_a_second_knight_step_and_check() {
    for occupied in [false, true] {
        let mut pieces = vec![([9, 9], "ah", 0), ([3, 3], "ah", 1), ([5, 7], "ac", 0)];
        if occupied {
            pieces.push(([4, 5], "aa", 0));
        }
        let g = game(&pieces, &[]);
        assert_eq!(g.current().classical_attacked(1), occupied);
        assert_eq!(can_move(&g, [5, 7], [3, 3]), occupied);
    }
}

#[cfg(feature = "rensa")]
#[test]
fn chain_traversal_breaks_cycles_and_drops_use_native_support() {
    let g = game(
        &[
            ([9, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([4, 5], "ae", 0),
            ([5, 5], "ae", 0),
            ([5, 6], "aa", 0),
        ],
        &[("ad", 1)],
    );
    assert!(can_move(&g, [5, 6], [3, 4]));
    assert!(!can_move(&g, [4, 5], [3, 4]));
    assert!(g.moves().contains(&ClassicalMove::drop(PieceId(3), [3, 4])));
    assert!(!g.moves().contains(&ClassicalMove::drop(PieceId(3), [1, 1])));
}

#[cfg(feature = "checker-shogi")]
#[test]
fn checker_multi_jump_prefix_preserves_earlier_promotion_and_reserves() {
    let g = game(
        &[
            ([9, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([5, 5], "ad", 0),
            ([4, 4], "aa", 1),
            ([2, 4], "al", 1),
            ([2, 6], "aa", 1),
            ([7, 7], "aa", 0),
        ],
        &[],
    );
    assert!(!can_move(&g, [7, 7], [7, 6]));
    assert!(g.requires_tactical_move());
    let mut request: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
    request["pending"] = serde_json::json!({"from": [5, 5], "path": [[3, 3], [1, 5]]});
    let mut pending = CompiledGame::parse(&request.to_string()).unwrap();
    assert_ne!(g.position_hash(), pending.position_hash());
    let complete = CheckerPath::from_steps(&[[3, 3], [1, 5], [3, 7]]).unwrap();
    let promote = ClassicalMove::board_turn([5, 5], complete, true);
    assert_eq!(pending.moves().len(), 2);
    pending.play(promote).unwrap();
    let p = pending.current();
    assert_eq!(
        Position::<Selected>::def(p.cells[Position::<Selected>::idx([3, 7])].unwrap()).id,
        "al"
    );
    assert_eq!(p.hands.count(0, PieceId(0)), 2);
    assert_eq!(p.hands.count(0, PieceId(3)), 1);
    assert_eq!(p.side, 1);
    assert_eq!(
        CompiledGame::parse(&pending.to_json())
            .unwrap()
            .position_hash(),
        pending.position_hash()
    );
    request["pending"]["path"] = serde_json::json!([[3, 3], [1, 5], [3, 7]]);
    assert!(CompiledGame::parse(&request.to_string()).is_err());
}

#[cfg(feature = "checker-shogi")]
#[test]
fn unsafe_checker_capture_is_available_but_does_not_force_capture() {
    let g = game(
        &[
            ([5, 7], "ah", 0),
            ([1, 1], "ah", 1),
            ([5, 6], "ad", 0),
            ([8, 7], "aa", 0),
            ([5, 1], "ab", 1),
            ([4, 5], "aa", 1),
        ],
        &[],
    );
    assert!(!g.current().classical_attacked(0));
    assert!(can_move(&g, [8, 7], [8, 6]));
    assert!(!g.requires_tactical_move());
    let mut next = g.clone();
    next.play(ClassicalMove::board([5, 6], Path::one([3, 4]), false))
        .unwrap();
    assert!(next.current().classical_attacked(0));
}

#[cfg(feature = "checker-shogi")]
#[test]
fn checker_mate_can_be_escaped_by_blocking_the_landing_square() {
    let pieces = [
        ([5, 5], "ah", 0),
        ([1, 1], "ah", 1),
        ([5, 3], "aa", 0),
        ([4, 5], "aa", 0),
        ([4, 6], "aa", 0),
        ([6, 4], "aa", 0),
        ([6, 5], "aa", 0),
        ([6, 6], "aa", 0),
        ([5, 4], "ae", 1),
        ([4, 4], "ac", 1),
        ([3, 3], "aa", 1),
        ([6, 3], "aa", 1),
    ];
    let mate = game(&pieces, &[]);
    assert!(mate.current().classical_attacked(0));
    assert_eq!(mate.outcome(), Outcome::win(1));
    assert!(mate.moves().is_empty());

    let mut escape = game(&pieces, &[("ae", 1)]);
    assert_eq!(escape.outcome(), Outcome::ONGOING);
    escape
        .play(ClassicalMove::drop(PieceId(4), [5, 6]))
        .unwrap();
    assert!(!escape.current().classical_attacked(0));
}
