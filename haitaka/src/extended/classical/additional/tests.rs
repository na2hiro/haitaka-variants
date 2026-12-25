use super::*;

fn position<R: ClassicalRule>(
    side_to_move: u8,
    pieces: &[([u16; 2], &str, u8)],
    state: R::State,
) -> Position<R> {
    Position::from_wire(&WirePosition {
        side_to_move,
        pieces: pieces
            .iter()
            .map(|&(at, species, side)| ClassicalPiece::make(at, species, side, None))
            .collect(),
        hands: Default::default(),
        state,
    })
    .unwrap()
}

fn mv<R: ClassicalRule>(from: [u16; 2], to: [u16; 2], promote: bool) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::one(to), promote)
}

fn two<R: ClassicalRule>(from: [u16; 2], via: [u16; 2], to: [u16; 2]) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::two(via, to), false)
}

#[test]
fn gyaku_uses_own_camp_and_allows_immobile_moves_and_drops() {
    let pieces = [
        ([5, 1], "ah", 0),
        ([5, 9], "ah", 1),
        ([3, 2], "aa", 0),
        ([2, 5], "ag", 0),
    ];
    let mut wire = position::<Gyaku>(0, &pieces, ClassicalState::default()).to_wire();
    wire.hands[0].insert("ab".into(), 1);
    let g = ClassicalGame::<Gyaku>::root(Position::from_wire(&wire).unwrap());
    let moves = g.moves();
    assert!(moves.contains(&mv([3, 2], [3, 1], false)));
    assert!(!moves.contains(&mv([3, 2], [3, 1], true)));
    assert!(moves.contains(&mv([2, 5], [2, 7], true)));
    assert!(!moves.contains(&mv([2, 5], [2, 4], true)));
    assert!(moves.contains(&ClassicalMove::drop(PieceId(1), [1, 1])));
}

#[test]
fn footwork_wraps_king_steps_and_attacks_only_on_files() {
    let pieces = [
        ([1, 5], "ah", 0),
        ([9, 4], "ah", 1),
        ([1, 8], "ag", 0),
        ([2, 8], "aa", 0),
    ];
    let g = ClassicalGame::root(position::<Footwork>(0, &pieces, ClassicalState::default()));
    assert!(g.current().classical_attacked(0));
    assert!(g.current().classical_attacked(1));
    let moves = g.moves();
    assert!(moves.contains(&mv([1, 5], [9, 5], false)));
    assert!(!moves.contains(&mv([1, 8], [9, 8], false)));
    let edge = [([1, 1], "ah", 0), ([5, 5], "ah", 1)];
    let g = ClassicalGame::root(position::<Footwork>(0, &edge, ClassicalState::default()));
    assert!(!g.moves().contains(&mv([1, 1], [9, 9], false)));
}

#[test]
fn footwork_checkmate_ends_play_despite_allowing_ignored_checks() {
    let pieces = [
        ([1, 1], "ah", 0),
        ([5, 5], "ah", 1),
        ([1, 3], "ag", 1),
        ([9, 3], "ag", 1),
        ([2, 2], "ae", 1),
        ([3, 3], "af", 1),
        ([6, 8], "ae", 0),
    ];
    let mut g = ClassicalGame::root(position::<Footwork>(0, &pieces, ClassicalState::default()));
    assert_eq!(g.outcome(), Outcome::win(1));
    assert!(g.moves().is_empty());
    assert!(g.play(mv([6, 8], [6, 7], false)).is_err());
}

#[test]
fn history_may_go_on_after_a_mate_shogitter_does_not_call() {
    let pieces = [
        ([4, 9], "ah", 0),
        ([4, 4], "aa", 0),
        ([3, 3], "ak", 0),
        ([4, 2], "ah", 1),
        ([3, 1], "ad", 1),
        ([4, 1], "ae", 1),
        ([5, 1], "ag", 1),
        ([3, 2], "ae", 1),
    ];
    let mut g = ClassicalGame::root(position::<Footwork>(0, &pieces, ClassicalState::default()));
    g.play(mv([4, 4], [4, 3], true)).unwrap();
    assert_eq!(g.outcome(), Outcome::win(0));
    // Taking one checker leaves the other check, which the rule allows.
    let reply = mv([3, 2], [4, 3], false);
    assert!(g.clone().play(reply).is_err());
    g.push(reply);
    let mut replayed = ClassicalGame::<Footwork>::parse(&g.to_json()).unwrap();
    let best = replayed.search(3, 10_000, 100_000).unwrap().best_move;
    assert_eq!(best, Some(mv([3, 3], [4, 2], false)));
    // A game that ended by capturing a king has no more moves.
    replayed.push(best.unwrap());
    replayed.push(mv([5, 1], [5, 2], false));
    assert!(ClassicalGame::<Footwork>::parse(&replayed.to_json()).is_err());
}

#[test]
fn doukin_protects_moved_or_dropped_pieces_and_preserves_the_safe_king_exception() {
    let pieces = [
        ([5, 5], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 7], "ag", 0),
        ([4, 3], "aa", 1),
    ];
    let mut g = ClassicalGame::root(position::<Doukin>(1, &pieces, DoukinState::default()));
    g.play(mv([4, 3], [4, 4], false)).unwrap();
    let parsed = ClassicalGame::<Doukin>::parse(&g.to_json()).unwrap();
    assert_eq!(parsed.current().state.last_destination(), Some([4, 4]));
    assert!(!parsed.moves().contains(&mv([4, 7], [4, 4], false)));
    assert!(parsed.moves().contains(&mv([5, 5], [4, 4], false)));
    let mut wire = parsed.current().to_wire();
    wire.pieces
        .push(ClassicalPiece::make([6, 2], "af", 1, None));
    let defended = ClassicalGame::<Doukin>::root(Position::from_wire(&wire).unwrap());
    assert!(!defended.moves().contains(&mv([5, 5], [4, 4], false)));
    wire.state = DoukinState::default();
    let unprotected = ClassicalGame::<Doukin>::root(Position::from_wire(&wire).unwrap());
    assert_ne!(defended.position_hash(), unprotected.position_hash());
    assert!(unprotected.moves().contains(&mv([4, 7], [4, 4], false)));

    let mut wire = position::<Doukin>(1, &pieces[..3], DoukinState::default()).to_wire();
    wire.hands[1].insert("aa".into(), 1);
    let mut g = ClassicalGame::<Doukin>::root(Position::from_wire(&wire).unwrap());
    g.play(ClassicalMove::drop(PieceId(0), [4, 4])).unwrap();
    assert_eq!(g.current().state.last_destination(), Some([4, 4]));
    assert!(!g.moves().contains(&mv([4, 7], [4, 4], false)));
}

#[test]
fn doukin_rejects_invalid_last_destinations() {
    let pieces = [([5, 9], "ah", 0), ([5, 1], "ah", 1)];
    let mut wire = position::<Doukin>(0, &pieces, DoukinState::default()).to_wire();
    for square in [[0, 4], [2, 2], [5, 9]] {
        wire.state.set_last_destination(square);
        assert!(Position::<Doukin>::from_wire(&wire).is_err());
    }
}

#[test]
fn doukin_counts_the_initial_position_for_repetition() {
    let pieces = [([2, 8], "ah", 0), ([8, 2], "ah", 1)];
    let mut g = ClassicalGame::root(position::<Doukin>(0, &pieces, DoukinState::default()));
    for _ in 0..3 {
        for (from, to) in [
            ([2, 8], [2, 7]),
            ([8, 2], [8, 3]),
            ([2, 7], [2, 8]),
            ([8, 3], [8, 2]),
        ] {
            g.play(mv(from, to, false)).unwrap();
        }
    }
    assert_eq!(g.outcome(), Outcome::DRAW);
}

#[test]
fn shishi_cannot_take_a_lion_guarded_by_a_pawn_even_after_taking_the_pawn() {
    let pieces = [
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 3], "bl", 0),
        ([4, 5], "bl", 1),
        ([4, 4], "aa", 1),
    ];
    let g = ClassicalGame::root(position::<Shishi>(0, &pieces, ClassicalState::default()));
    assert!(!g.moves().contains(&mv([4, 3], [4, 5], false)));
    assert!(!g.moves().contains(&two([4, 3], [4, 4], [4, 5])));
    assert!(g.moves().contains(&mv([4, 3], [4, 4], false)));

    let g = ClassicalGame::root(position::<Shishi>(
        0,
        &pieces[..4],
        ClassicalState::default(),
    ));
    assert!(g.moves().contains(&mv([4, 3], [4, 5], false)));
    assert!(g.moves().contains(&two([4, 3], [4, 4], [4, 5])));
}

#[test]
fn shishi_pending_prefix_and_second_royal_survive_replay() {
    let pieces = [
        ([1, 9], "ah", 0),
        ([4, 4], "ah", 1),
        ([9, 1], "cg", 1),
        ([4, 6], "bl", 0),
    ];
    let g = ClassicalGame::root(position::<Shishi>(0, &pieces, ClassicalState::default()));
    let mut req: serde_json::Value = serde_json::from_str(&g.to_json()).unwrap();
    req["pending"] = serde_json::json!({"from":[4,6],"via":[4,5]});
    let mut g = ClassicalGame::<Shishi>::parse(&req.to_string()).unwrap();
    let action = two([4, 6], [4, 5], [4, 4]);
    assert!(g.moves().contains(&action));
    g.play(action).unwrap();
    assert_eq!(g.outcome(), Outcome::ONGOING);
    assert_eq!(g.current().royals(1), 1);
    assert_eq!(
        ClassicalGame::<Shishi>::parse(&g.to_json())
            .unwrap()
            .position_hash(),
        g.position_hash()
    );
}
