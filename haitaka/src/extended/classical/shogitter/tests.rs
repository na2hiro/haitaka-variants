use super::*;
use crate::extended::classical::compiled::{CompiledGame, Selected};

#[cfg(any(feature = "naname", feature = "shibori", feature = "taihou"))]
fn game(pieces: &[([u16; 2], &str, u8)], hands: &[(&str, u16)], ply: u8) -> CompiledGame {
    let mut state = <Selected as CaptureRoyalRule>::State::default();
    state.set_ply(ply);
    CompiledGame::root(
        Position::from_wire(&WirePosition {
            side_to_move: ply % 2,
            pieces: pieces
                .iter()
                .map(|&(at, id, color)| ClassicalPiece::make(at, id, color, None))
                .collect(),
            hands: [
                hands.iter().map(|&(id, n)| (id.into(), n)).collect(),
                BTreeMap::new(),
            ],
            state,
        })
        .unwrap(),
    )
}

#[cfg(any(feature = "naname", feature = "shibori", feature = "taihou"))]
fn step(from: [u16; 2], to: [u16; 2], promotes: bool) -> ClassicalMove<Selected> {
    ClassicalMove::board(from, Path::one(to), promotes)
}

#[cfg(any(feature = "naname", feature = "fuseki", feature = "shibori"))]
fn drop(id: u16, to: [u16; 2]) -> ClassicalMove<Selected> {
    ClassicalMove::drop(PieceId(id), to)
}

#[test]
fn start_search_and_history_replay() {
    let mut game = CompiledGame::start();
    let initial = game.to_json();
    let hash = game.position_hash();
    let best = game.search(2, 10_000, 1000).unwrap().best_move.unwrap();
    assert_eq!(game.to_json(), initial);
    assert_eq!(game.position_hash(), hash);
    game.play(best).unwrap();
    let replayed = CompiledGame::parse(&game.to_json()).unwrap();
    assert_eq!(game.position_hash(), replayed.position_hash());
    assert_eq!(game.moves(), replayed.moves());
}

#[cfg(feature = "naname")]
#[test]
fn diagonal_promotion_files_and_dead_squares() {
    let game = game(
        &[
            ([9, 9], "bw", 0),
            ([8, 1], "bw", 1),
            ([5, 4], "bp", 0),
            ([2, 5], "bp", 0),
            ([4, 2], "bq", 0),
        ],
        &[("bp", 1), ("br", 1)],
        0,
    );
    let moves = game.moves();
    assert!(moves.contains(&step([5, 4], [4, 3], true)));
    assert!(moves.contains(&step([5, 4], [4, 3], false)));
    assert!(moves.contains(&step([4, 2], [3, 1], true)));
    assert!(!moves.contains(&step([4, 2], [3, 1], false)));
    assert!(!moves.contains(&drop(0, [6, 5]))); // x - y = 1
    assert!(moves.contains(&drop(0, [5, 5])));
    assert!(!moves.contains(&drop(2, [2, 2])));
    assert!(moves.contains(&drop(2, [2, 3])));
}

#[cfg(feature = "naname")]
#[test]
fn a_pawn_can_stop_on_a_dead_square_outside_the_promotion_zone() {
    let mut game = game(
        &[([9, 9], "bw", 0), ([9, 1], "bw", 1), ([2, 9], "bp", 0)],
        &[("bp", 1)],
        0,
    );
    assert!(!game.moves().contains(&drop(0, [1, 7])));
    game.play(step([2, 9], [1, 8], false)).unwrap();
    assert!(CompiledGame::parse(&game.to_json()).is_ok());
}

#[cfg(feature = "rokuroku")]
#[test]
fn each_player_places_six_pieces_and_uses_one_major() {
    let mut game = CompiledGame::start();
    assert_eq!(game.moves().len(), 42);
    for (i, id) in [4, 1, 2, 3, 6, 7].into_iter().enumerate() {
        let file = i as u16 + 1;
        game.play(ClassicalMove::drop(PieceId(id), [file, 6]))
            .unwrap();
        let other = if id == 4 { 5 } else { id };
        game.play(ClassicalMove::drop(PieceId(other), [7 - file, 1]))
            .unwrap();
        if i == 0 {
            assert_eq!(game.current().hands.count(0, PieceId(5)), 0);
            assert_eq!(game.current().hands.count(1, PieceId(4)), 0);
        }
        assert_eq!(game.outcome(), Outcome::ONGOING);
    }
    assert_eq!(game.current().state.ply(), 12);
    assert!(
        game.current()
            .to_wire()
            .hands
            .iter()
            .all(BTreeMap::is_empty)
    );
    assert!(
        game.moves()
            .iter()
            .any(|mv| matches!(mv, ClassicalMove::Move { .. }))
    );
    assert!(CompiledGame::parse(&game.to_json()).is_ok());
}

#[cfg(feature = "fuseki")]
#[test]
fn setup_restricts_files_and_ends_after_forty_drops() {
    let mut game = CompiledGame::start();
    assert_eq!(game.moves().len(), 8 * 9 * 4);
    assert!(!game.moves().contains(&drop(0, [5, 5])));
    for (offset, id) in [1, 2, 3].into_iter().enumerate() {
        game.play(drop(id, [1, 9 - offset as u16])).unwrap();
        game.play(drop(id, [9, 1 + offset as u16])).unwrap();
    }
    assert!(!game.moves().contains(&drop(6, [1, 6])));
    assert!(game.moves().contains(&drop(0, [1, 6])));
    for file in 1..=9 {
        game.play(drop(0, [file, 6])).unwrap();
        game.play(drop(0, [10 - file, 4])).unwrap();
    }
    while game.current().in_setup() {
        assert_eq!(game.outcome(), Outcome::ONGOING);
        let chosen = game.moves()[0];
        assert!(matches!(chosen, ClassicalMove::Drop { .. }));
        game.play(chosen).unwrap();
    }
    assert_eq!(game.current().state.ply(), 40);
    assert!(
        game.current()
            .to_wire()
            .hands
            .iter()
            .all(BTreeMap::is_empty)
    );
    assert!(
        game.moves()
            .iter()
            .any(|mv| matches!(mv, ClassicalMove::Move { .. }))
    );
    assert!(CompiledGame::parse(&game.to_json()).is_ok());
}

#[cfg(feature = "shibori")]
#[test]
fn shrinking_is_part_of_the_move_and_part_of_search_identity() {
    let pieces = [
        ([2, 8], "ah", 0),
        ([2, 2], "ah", 1),
        ([5, 3], "aa", 0),
        ([5, 5], "ae", 1),
        ([1, 7], "ag", 0),
    ];
    let mut early = game(&pieces, &[("aa", 1)], 49);
    assert_ne!(
        early.context_key(),
        game(&pieces, &[("aa", 1)], 47).context_key()
    );
    let mv = step([5, 5], [5, 4], false);
    early.play(mv).unwrap();
    assert_eq!(early.current().state.ply(), 50);
    assert!(early.current().cells[Position::<Selected>::idx([1, 7])].is_none());
    assert_eq!(early.current().hands.count(1, PieceId(5)), 0);
    assert!(early.moves().contains(&step([5, 3], [5, 2], true)));
    assert!(!early.moves().contains(&step([5, 3], [5, 2], false)));
    assert!(!early.moves().contains(&drop(0, [4, 2])));
    assert!(!early.moves().contains(&drop(0, [1, 4])));
    assert!(CompiledGame::parse(&early.to_json()).is_ok());

    let mut late = game(&pieces[..4], &[], 79);
    late.play(mv).unwrap();
    assert_eq!(late.outcome(), Outcome::DRAW);
    assert!(late.moves().is_empty());
    assert!(CompiledGame::parse(&late.to_json()).is_ok());
}

#[cfg(feature = "shibori")]
#[test]
fn knight_that_cannot_promote_on_rank_four_gives_no_check() {
    let game = game(
        &[([3, 7], "ah", 0), ([4, 4], "ah", 1), ([5, 6], "ac", 0)],
        &[],
        80,
    );
    assert!(!game.current().classical_attacked(1));
    assert!(!game.moves().contains(&step([5, 6], [4, 4], false)));
    assert!(!game.moves().contains(&step([5, 6], [4, 4], true)));
}

#[cfg(feature = "taihou")]
#[test]
fn cannons_use_a_screen_to_capture_and_can_gain_a_check_from_a_drop() {
    for (species, quiet_before, quiet_after) in
        [("0t", true, false), ("0u", false, true), ("0x", true, true)]
    {
        let game = game(
            &[
                ([9, 9], "ah", 0),
                ([2, 1], "ah", 1),
                ([5, 5], species, 0),
                ([5, 7], "1b", 0),
                ([5, 9], "ae", 1),
                ([6, 6], "1b", 1),
            ],
            &[],
            0,
        );
        let moves = game.moves();
        assert_eq!(moves.contains(&step([5, 5], [5, 6], false)), quiet_before);
        assert_eq!(moves.contains(&step([5, 5], [5, 8], false)), quiet_after);
        assert!(moves.contains(&step([5, 5], [5, 9], false)));
        assert!(!moves.contains(&step([5, 5], [6, 6], false)));
        assert_eq!(
            moves.contains(&step([5, 5], [7, 7], false)),
            species == "0x"
        );
    }

    let game = game(
        &[([5, 9], "ah", 0), ([9, 1], "ah", 1), ([5, 1], "0t", 1)],
        &[("1b", 1)],
        0,
    );
    assert!(!game.current().classical_attacked(0));
    assert!(
        !game
            .moves()
            .contains(&ClassicalMove::drop(PieceId(0), [5, 6]))
    );
    assert!(
        game.moves()
            .contains(&ClassicalMove::drop(PieceId(0), [4, 9]))
    );
}
