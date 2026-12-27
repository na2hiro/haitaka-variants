use super::*;

fn make_game<R: ClassicalRule>(placements: &[([u16; 2], &str, u8)]) -> ClassicalGame<R> {
    ClassicalGame::root(
        Position::from_wire(&WirePosition {
            side_to_move: 0,
            pieces: placements
                .iter()
                .map(|&(at, id, color)| ClassicalPiece::make(at, id, color, None))
                .collect(),
            hands: Default::default(),
            state: Default::default(),
        })
        .unwrap(),
    )
}

fn mv<R: ClassicalRule>(from: [u16; 2], to: [u16; 2], promote: bool) -> ClassicalMove<R> {
    ClassicalMove::board(from, Path::one(to), promote)
}

fn at<R: ClassicalRule>(game: &ClassicalGame<R>, at: [u16; 2]) -> Option<(&'static str, u8)> {
    game.current().cells[Position::<R>::idx(at)].map(|c| (Position::<R>::def(c).id, c.color))
}

fn validate<R: ClassicalRule>(g: &ClassicalGame<R>) {
    let current = g.current();
    let rebuilt = Position::<R>::from_wire(&current.to_wire()).unwrap();
    assert_eq!(current.search_key(), rebuilt.search_key());
    assert_eq!(current.material, rebuilt.material);
    assert_eq!(current.occupied, rebuilt.occupied);
    assert_eq!(current.kinds, rebuilt.kinds);
    assert_eq!(current.royal_counts, rebuilt.royal_counts);
    let replay = ClassicalGame::<R>::parse(&g.to_json()).unwrap();
    assert_eq!(replay.context_key(), g.context_key());
    assert_eq!(replay.outcome(), g.outcome());
}

#[test]
fn gravity_packs_affected_ranks_in_order() {
    let mut g = make_game::<Gravity>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([5, 7], "aa", 0),
        ([2, 6], "ac", 1),
        ([8, 6], "ab", 0),
    ]);
    g.play(mv([5, 7], [5, 6], false)).unwrap();
    assert_eq!(at(&g, [1, 6]), Some(("ac", 1)));
    assert_eq!(at(&g, [2, 6]), Some(("aa", 0)));
    assert_eq!(at(&g, [3, 6]), Some(("ab", 0)));
    assert_eq!(at(&g, [1, 1]), Some(("ah", 1)));
    validate(&g);
}

#[test]
fn coin_is_transparent_and_can_be_landed_on_but_cannot_overlap() {
    let mut g = make_game::<Coin>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([5, 7], "ag", 0),
        ([5, 5], "bn", 9),
        ([5, 2], "aa", 1),
    ]);
    assert!(!g.moves().contains(&mv([5, 7], [5, 4], false)));
    assert!(!g.moves().contains(&mv([5, 7], [5, 1], true)));
    g.play(mv([5, 7], [5, 5], false)).unwrap();
    assert_eq!(at(&g, [5, 3]), Some(("bn", 0)));
    assert!(
        g.current()
            .to_wire()
            .pieces
            .iter()
            .any(|p| p.piece == "bn" && p.color == 9)
    );
    assert!(g.current().to_wire().hands[0].is_empty());
    validate(&g);
}

#[test]
fn kiruke_rebirth_demotes_the_victim() {
    let mut g = make_game::<Kiruke>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 6], "ag", 0),
        ([4, 4], "am", 1),
    ]);
    g.play(mv([4, 6], [4, 4], false)).unwrap();
    assert_eq!(at(&g, [2, 2]), Some(("af", 1)));
    assert!(g.current().to_wire().hands[0].is_empty());
    validate(&g);
}

#[test]
fn kiruke_king_capture_wins_even_when_home_is_empty() {
    for side in [0, 1] {
        let enemy = side ^ 1;
        let orient = |[file, rank]: [u16; 2]| [file, if side == 0 { rank } else { 10 - rank }];
        let from = orient([4, 6]);
        let to = orient([4, 4]);
        let home = orient([5, 1]);
        let pieces = [
            ClassicalPiece::make(orient([1, 9]), "ah", side, None),
            ClassicalPiece::make(to, "ah", enemy, None),
            ClassicalPiece::make(from, "ag", side, None),
        ];
        let position = Position::from_wire(&WirePosition {
            side_to_move: side,
            pieces: pieces.into(),
            hands: Default::default(),
            state: Default::default(),
        })
        .unwrap();
        let mut g = ClassicalGame::<Kiruke>::root(position);
        g.play(mv(from, to, false)).unwrap();
        assert_eq!(at(&g, home), None);
        assert_eq!(at(&g, to), Some(("ag", side)));
        assert_eq!(g.outcome(), Outcome::win(side));
        assert!(g.moves().is_empty());
        validate(&g);
    }
}

#[test]
fn anti_kiruke_rebirth_preserves_the_movers_promotion() {
    let mut g = make_game::<AntiKiruke>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 6], "ag", 0),
        ([4, 3], "aa", 1),
    ]);
    g.play(mv([4, 6], [4, 3], true)).unwrap();
    assert_eq!(at(&g, [2, 8]), Some(("an", 0)));
    assert_eq!(at(&g, [4, 3]), None);
    assert_eq!(g.current().to_wire().hands[0]["aa"], 1);
    validate(&g);
}

#[test]
fn donden_swap_cannot_create_nifu() {
    let layout = [
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([5, 5], "ag", 0),
        ([4, 4], "aa", 1),
        ([4, 7], "aa", 0),
    ];
    let action = mv([5, 5], [4, 5], false);
    assert!(!make_game::<DondenGaeshi>(&layout).moves().contains(&action));
    let mut g = make_game::<DondenGaeshi>(&layout[..4]);
    g.play(action).unwrap();
    assert_eq!(at(&g, [4, 4]), Some(("ag", 1)));
    assert_eq!(at(&g, [4, 5]), Some(("aa", 0)));
    validate(&g);
}

#[test]
fn underwater_removes_pieces_cut_off_from_the_edge() {
    let mut g = make_game::<Underwater>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([1, 5], "aa", 0),
        ([2, 5], "ae", 0),
        ([3, 5], "aa", 1),
    ]);
    g.play(mv([2, 5], [2, 4], false)).unwrap();
    assert_eq!(at(&g, [1, 5]), Some(("aa", 0)));
    assert_eq!(at(&g, [2, 4]), None);
    assert_eq!(at(&g, [3, 5]), None);
    assert!(g.current().to_wire().hands.iter().all(BTreeMap::is_empty));
    validate(&g);
}

#[test]
fn reversi_flips_color_and_records_the_nifu_loss() {
    let mut g = make_game::<Reversi>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([2, 5], "ag", 0),
        ([4, 5], "aa", 1),
        ([5, 5], "ae", 0),
        ([4, 7], "aa", 0),
    ]);
    g.play(mv([2, 5], [3, 5], false)).unwrap();
    assert_eq!(at(&g, [4, 5]), Some(("aa", 0)));
    assert_eq!(g.outcome(), Outcome::win(1));
    assert!(g.moves().is_empty());
    validate(&g);
}

#[test]
fn nuclear_flips_the_face_and_can_lose_for_the_other_side() {
    let mut g = make_game::<Nuclear>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 8], "ag", 0),
        ([4, 3], "ai", 1),
        ([4, 2], "aa", 1),
    ]);
    g.play(mv([4, 8], [4, 5], false)).unwrap();
    assert_eq!(at(&g, [4, 3]), Some(("aa", 1)));
    assert_eq!(g.outcome(), Outcome::win(0));
    validate(&g);
}

#[test]
fn epoxy_translates_the_component_and_rejects_offboard_members() {
    let mut g = make_game::<Epoxy>(&[
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 6], "ag", 0),
        ([4, 5], "aa", 1),
        ([4, 4], "aa", 0),
    ]);
    assert!(g.moves().contains(&mv([4, 6], [4, 3], true)));
    assert!(!g.moves().contains(&mv([4, 6], [4, 2], true)));
    g.play(mv([4, 6], [4, 5], false)).unwrap();
    assert_eq!(at(&g, [4, 5]), Some(("ag", 0)));
    assert_eq!(at(&g, [4, 4]), Some(("aa", 1)));
    assert_eq!(at(&g, [4, 3]), Some(("aa", 0)));
    assert!(g.current().to_wire().hands.iter().all(BTreeMap::is_empty));
    validate(&g);
}

#[test]
fn epoxy_projection_rejects_nifu_and_collision_for_attached_pieces() {
    let mut layout = [
        ([1, 9], "ah", 0),
        ([9, 1], "ah", 1),
        ([4, 6], "ag", 0),
        ([4, 5], "aa", 1),
        ([5, 3], "aa", 1),
    ];
    let action = mv([4, 6], [5, 6], false);
    assert!(make_game::<Epoxy>(&layout[..4]).moves().contains(&action));
    assert!(!make_game::<Epoxy>(&layout).moves().contains(&action));

    layout[4] = ([5, 5], "ae", 1);
    assert!(!make_game::<Epoxy>(&layout).moves().contains(&action));
}

#[test]
fn atomic_explodes_capturer_and_nonpawns_and_protects_the_own_king() {
    let mut layout = [
        ([1, 9], "ah", 0),
        ([5, 3], "ah", 1),
        ([4, 6], "ag", 0),
        ([4, 4], "aa", 1),
        ([3, 4], "aa", 0),
        ([3, 5], "ae", 0),
        ([5, 4], "af", 1),
    ];
    let action = mv([4, 6], [4, 4], false);
    let mut g = make_game::<Atomic>(&layout);
    g.play(action).unwrap();
    assert_eq!(g.outcome(), Outcome::win(0));
    assert_eq!(at(&g, [3, 4]), Some(("aa", 0)));
    for square in [[4, 4], [3, 5], [5, 4], [5, 3]] {
        assert_eq!(at(&g, square), None);
    }
    assert_eq!(
        g.current().to_wire().hands[0],
        BTreeMap::from([("aa".into(), 1), ("af".into(), 1), ("ah".into(), 1),])
    );
    validate(&g);

    layout[0].0 = [5, 5];
    assert!(!make_game::<Atomic>(&layout).moves().contains(&action));
}
