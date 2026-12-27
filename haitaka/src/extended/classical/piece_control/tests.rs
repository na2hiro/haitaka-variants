use super::*;
use crate::extended::classical::nnue::FeatureLayout;
use std::collections::BTreeSet;

fn game<R: ClassicalRule>(
    side: u8,
    pieces: &[([u16; 2], &str, u8)],
    state: R::State,
    hands: [BTreeMap<String, u16>; 2],
) -> ClassicalGame<R> {
    let position = Position::from_wire(&WirePosition {
        side_to_move: side,
        pieces: pieces
            .iter()
            .map(|&(at, piece, color)| ClassicalPiece::make(at, piece, color, None))
            .collect(),
        hands,
        state,
    })
    .unwrap();
    ClassicalGame::root(position)
}

fn mv<R: ClassicalRule>(from: [u16; 2], to: [u16; 2]) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::one(to), false)
}

fn play<R: ClassicalRule>(game: &mut ClassicalGame<R>, mv: ClassicalMove<R>) {
    let layout = FeatureLayout::new().unwrap();
    let before = game.current().clone();
    game.play(mv).unwrap();
    let after = game.current().clone();
    let restored = ClassicalGame::<R>::parse(&game.to_json()).unwrap();
    assert_eq!(restored.current(), &after);
    assert_eq!(restored.moves(), game.moves());

    let mut rows: [BTreeSet<_>; 2] =
        std::array::from_fn(|color| layout.rows(&before, color as u8).collect());
    layout.update(&before, &after, mv, |color, row, add| {
        if add {
            assert!(rows[color].insert(row));
        } else {
            assert!(rows[color].remove(&row));
        }
    });
    for (color, rows) in rows.into_iter().enumerate() {
        assert_eq!(rows, layout.rows(&after, color as u8).collect());
    }
    game.pop();
    assert_eq!(game.current(), &before);
    game.push(mv);
    assert_eq!(game.current(), &after);
}

#[cfg(feature = "kokose")]
#[test]
fn kokose_alternates_piece_colors_and_switches_players_every_three_actions() {
    use multi_turn::Kokose;
    let mut game = ClassicalGame::<Kokose>::start();
    assert_eq!(game.perft(2), 900);
    for phase in 0..6 {
        assert_eq!(game.current().side, phase / 3);
        assert_eq!(game.current().active_color(), phase % 2);
        let (from_rank, to_rank) = if phase % 2 == 0 { (7, 6) } else { (3, 4) };
        let file = u16::from(phase / 2 + 1);
        play(&mut game, mv([file, from_rank], [file, to_rank]));
    }
    assert_eq!(game.current().state, Kokose::initial_state());
}

#[cfg(feature = "kokose")]
#[test]
fn kokose_second_action_checks_the_moved_colors_king_and_uses_its_reserve() {
    use multi_turn::Kokose;
    let mut game = game::<Kokose>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([5, 1], "ah", 1),
            ([1, 1], "ag", 0),
            ([3, 1], "ad", 1),
            ([9, 7], "aa", 0),
        ],
        Default::default(),
        [BTreeMap::new(), BTreeMap::from([("ae".into(), 1)])],
    );
    play(&mut game, mv([9, 7], [9, 6]));
    assert!(!game.moves().contains(&mv([3, 1], [3, 2])));
    play(&mut game, ClassicalMove::drop(PieceId(6), [7, 5]));
    assert_eq!(
        game.current().cells[Position::<Kokose>::idx([7, 5])]
            .unwrap()
            .color,
        1
    );
    assert_eq!(game.current().hands.count(1, PieceId(6)), 0);
}

#[cfg(feature = "kokose")]
#[test]
fn kokose_can_lose_by_mating_with_the_opponents_pieces() {
    use multi_turn::Kokose;
    let mut game = game::<Kokose>(
        0,
        &[
            ([1, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([1, 6], "ag", 1),
            ([1, 7], "ad", 1),
            ([2, 7], "ae", 1),
            ([3, 8], "af", 1),
            ([9, 7], "aa", 0),
        ],
        Default::default(),
        Default::default(),
    );
    play(&mut game, mv([9, 7], [9, 6]));
    play(&mut game, mv([1, 7], [2, 6]));
    assert_eq!(game.current().side, 0);
    assert_eq!(game.outcome(), Outcome::win(1));
    assert!(game.moves().is_empty());
}

#[cfg(feature = "all-in")]
#[test]
fn all_in_forbids_only_an_immediate_return() {
    let mut game = game::<AllIn>(
        0,
        &[([5, 9], "ah", 0), ([5, 1], "ah", 1)],
        Default::default(),
        Default::default(),
    );
    play(&mut game, mv([5, 9], [5, 8]));
    let reverse = mv([5, 8], [5, 9]);
    assert!(game.play(reverse).is_err());
    let mut wire = game.current().to_wire();
    wire.state = AllInState::default();
    let unrestricted = ClassicalGame::root(Position::<AllIn>::from_wire(&wire).unwrap());
    assert_ne!(game.position_hash(), unrestricted.position_hash());
    assert!(unrestricted.moves().contains(&reverse));
    play(&mut game, mv([5, 1], [4, 1]));
    play(&mut game, reverse);
}

#[cfg(feature = "all-in")]
#[test]
fn all_in_can_move_the_checking_piece_to_escape() {
    let mut game = game::<AllIn>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([5, 4], "ag", 0),
            ([5, 1], "ah", 1),
            ([4, 1], "ae", 1),
            ([6, 1], "ae", 1),
            ([6, 2], "ae", 1),
            ([5, 2], "ae", 1),
        ],
        Default::default(),
        Default::default(),
    );
    play(&mut game, mv([5, 2], [4, 2]));
    assert_eq!(game.outcome(), Outcome::ONGOING);
    assert!(!game.moves().contains(&mv([4, 2], [5, 2])));
    play(&mut game, mv([5, 4], [6, 4]));
}

#[cfg(feature = "all-in")]
#[test]
fn all_in_uses_the_pieces_color_for_reserves_and_players_color_for_mate() {
    let mut game = ClassicalGame::<AllIn>::start();
    assert_eq!(game.perft(1), 60);
    for (from, to) in [([5, 3], [5, 4]), ([5, 4], [5, 5]), ([5, 5], [5, 6])] {
        play(&mut game, mv(from, to));
    }
    play(
        &mut game,
        ClassicalMove::board([5, 6], Path::one([5, 7]), true),
    );
    let drop = ClassicalMove::drop_with_color(PieceId(0), [5, 6], Some(1));
    assert!(game.moves().contains(&drop));
    assert!(
        !game
            .moves()
            .contains(&ClassicalMove::drop(PieceId(0), [5, 6]))
    );
    play(&mut game, drop);
    play(&mut game, mv([5, 9], [5, 8]));
    assert_eq!(game.outcome(), Outcome::win(1));
}

#[cfg(feature = "all-in")]
#[test]
fn all_in_cannot_unmask_or_create_check_with_an_opponent_piece() {
    let game = game::<AllIn>(
        0,
        &[
            ([5, 9], "ah", 0),
            ([9, 1], "ah", 1),
            ([5, 1], "ag", 1),
            ([5, 4], "ad", 1),
            ([4, 8], "ag", 1),
        ],
        Default::default(),
        [BTreeMap::new(), BTreeMap::from([("aa".into(), 1)])],
    );
    let moves = game.moves();
    assert!(!moves.contains(&mv([5, 4], [4, 5])));
    assert!(!moves.contains(&mv([4, 8], [5, 8])));
    assert!(!moves.contains(&ClassicalMove::drop_with_color(PAWN, [5, 8], Some(1))));
    assert!(moves.contains(&ClassicalMove::drop_with_color(PAWN, [4, 7], Some(1))));
}

fn reject_pawn_drop_mate<R: ClassicalRule>() {
    let game = game::<R>(
        0,
        &[
            ([9, 9], "ah", 0),
            ([1, 1], "ah", 1),
            ([2, 3], "ae", 0),
            ([3, 2], "af", 0),
        ],
        Default::default(),
        [BTreeMap::from([("aa".into(), 1)]), BTreeMap::new()],
    );
    let moves = game.moves();
    assert!(!moves.contains(&ClassicalMove::drop(PAWN, [1, 2])));
    assert!(moves.contains(&ClassicalMove::drop(PAWN, [1, 3])));
}

#[test]
fn pawn_drop_mate_is_illegal() {
    #[cfg(feature = "kokose")]
    reject_pawn_drop_mate::<multi_turn::Kokose>();
    #[cfg(feature = "all-in")]
    reject_pawn_drop_mate::<AllIn>();
}

#[cfg(feature = "all-in")]
#[test]
fn all_in_repetition_counts_board_and_reserves_independently_of_backflow() {
    let mut game = game::<AllIn>(
        0,
        &[([5, 9], "ah", 0), ([5, 1], "ah", 1)],
        Default::default(),
        Default::default(),
    );
    for _ in 0..3 {
        assert_eq!(game.outcome(), Outcome::ONGOING);
        for (from, to) in [
            ([5, 9], [5, 8]),
            ([5, 1], [5, 2]),
            ([5, 8], [5, 9]),
            ([5, 2], [5, 1]),
        ] {
            play(&mut game, mv(from, to));
        }
    }
    assert_eq!(game.outcome(), Outcome::DRAW);
    assert!(game.current().state.forbid_return.is_some());
}
