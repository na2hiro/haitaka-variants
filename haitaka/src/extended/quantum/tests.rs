use super::*;

fn masks_of(names: &[&[&str]]) -> Vec<u8> {
    names
        .iter()
        .map(|n| names_to_kinds(&n.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap())
        .collect()
}

#[test]
fn hall_propagation_resolves_exhausted_kinds() {
    let caps = caps_of(DEFAULT_COUNTS);
    // The bishop and rook are taken by two determined pieces, so every other
    // piece loses them; a third Ka|Hi piece is a contradiction.
    let mut m = masks_of(&[&["Ka"], &["Hi"], &["Ka", "Hi", "Fu"]]);
    assert!(propagate(&mut m, &caps));
    assert_eq!(m[2], FU);
    let mut m = masks_of(&[&["Ka", "Hi"], &["Ka", "Hi"], &["Ka", "Hi"]]);
    assert!(!propagate(&mut m, &caps));
    // Two pieces that are each Ka or Hi use both up (aimiai).
    let mut m = masks_of(&[&["Ka", "Hi"], &["Ka", "Hi"], &["Ka", "Hi", "Ou"]]);
    assert!(propagate(&mut m, &caps));
    assert_eq!(m[2], OU);
}

#[test]
fn start_positions_match_shogitter_move_counts() {
    // Shogitter's ShogiGame.getMoves() at the initial position of rule 108.
    assert_eq!(
        QPosition::start(rule_by_id(108).unwrap()).moves().len(),
        177
    );
    for r in RULES.iter() {
        let p = QPosition::start(r);
        assert_eq!(p.side, r.first);
        assert!(!p.moves().is_empty(), "rule {}", r.id);
        let wire = QGame::new(r).to_json();
        assert_eq!(validate_position_json(&wire).unwrap(), wire);
    }
}

#[test]
fn capturing_the_last_king_candidate_wins() {
    let rule = rule_by_id(108).unwrap();
    // Black's (1,7) moves as a bishop to capture White's unmoved (5,3) piece, etc.
    let mut g = QGame::new(rule);
    for _ in 0..200 {
        if g.outcome() != Outcome::ONGOING {
            break;
        }
        let moves = g.moves();
        let best = *moves
            .iter()
            .max_by_key(|&&m| g.current().capture_value(m))
            .unwrap();
        g.push(best);
    }
    assert_eq!(g.outcome().kind, "win");
}

/// Shogitter-generated oracle: `QUANTUM_ORACLE=path.jsonl cargo test ...`.
/// Each line holds a request, the canonical legal moves and every transition.
#[test]
fn shogitter_oracle() {
    let Ok(path) = std::env::var("QUANTUM_ORACLE") else {
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap();
    let (mut positions, mut transitions, mut failures) = (0, 0, 0);
    for (line_no, line) in text.lines().enumerate() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let request = v["request"].to_string();
        let game = match QGame::parse(&request) {
            Ok(g) => g,
            Err(e) => {
                failures += 1;
                eprintln!("line {line_no}: parse error {e}");
                continue;
            }
        };
        positions += 1;
        let expected_outcome: Outcome = Outcome {
            kind: match v["outcome"]["kind"].as_str().unwrap() {
                "win" => "win",
                "draw" => "draw",
                _ => "ongoing",
            },
            winner: v["outcome"]["winner"].as_u64().map(|w| w as u8),
        };
        if game.outcome() != expected_outcome {
            failures += 1;
            eprintln!(
                "line {line_no}: outcome {:?} != {:?}",
                game.outcome(),
                expected_outcome
            );
        }
        let mut ours: Vec<String> = game
            .moves()
            .iter()
            .map(|m| serde_json::to_value(m).unwrap().to_string())
            .collect();
        ours.sort();
        let mut theirs: Vec<String> = v["transitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["move"].to_string())
            .collect();
        theirs.sort();
        theirs.dedup();
        if ours != theirs {
            failures += 1;
            let missing: Vec<_> = theirs.iter().filter(|m| !ours.contains(m)).collect();
            let extra: Vec<_> = ours.iter().filter(|m| !theirs.contains(m)).collect();
            eprintln!(
                "line {line_no}: moves differ ({} vs {}); missing {}: {:?} extra {}: {:?}",
                ours.len(),
                theirs.len(),
                missing.len(),
                &missing[..missing.len().min(3)],
                extra.len(),
                &extra[..extra.len().min(3)]
            );
            if std::env::var("QUANTUM_ORACLE_VERBOSE").is_ok() {
                eprintln!("  {request}");
            }
            continue;
        }
        for t in v["transitions"].as_array().unwrap() {
            let mv: QMove = serde_json::from_value(t["move"].clone()).unwrap();
            let next = game.current().play_unchecked(mv);
            let expected: WireQPosition = serde_json::from_value(t["position"].clone()).unwrap();
            let mut expected = expected;
            expected.pieces.sort();
            for h in &mut expected.hands {
                h.sort();
            }
            transitions += 1;
            if next.to_wire() != expected {
                failures += 1;
                if failures < 20 {
                    eprintln!(
                        "line {line_no}: transition {} differs\n  ours   {}\n  theirs {}",
                        t["move"],
                        serde_json::to_string(&next.to_wire()).unwrap(),
                        serde_json::to_string(&expected).unwrap()
                    );
                }
            }
            let winner = t["outcome"]["winner"].as_u64().map(|w| w as u8);
            let ended = t["outcome"]["kind"].as_str() == Some("win");
            if (next.winner.is_some() || ended) && next.winner != winner {
                failures += 1;
                eprintln!(
                    "line {line_no}: transition {} winner {:?} != {winner:?}",
                    t["move"], next.winner
                );
            }
        }
    }
    eprintln!("oracle: {positions} positions, {transitions} transitions, {failures} failures");
    assert_eq!(failures, 0);
    assert!(positions > 0);
}

/// `cargo test --release -p haitaka --features quantum --lib quantum_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn quantum_speed() {
    let rule = rule_by_id(108).unwrap();
    for depth in 1..=3 {
        let mut g = QGame::new(rule);
        let t = Instant::now();
        let n = g.perft(depth);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        eprintln!(
            "perft({depth}) = {n} in {ms:.1} ms ({:.0} nodes/s)",
            n as f64 * 1000. / ms
        );
    }
    for d in 1..=4 {
        let mut g = QGame::new(rule);
        let r = search_position(&mut g, d, 60_000, 0).unwrap();
        eprintln!(
            "depth {d}: states {} {:.0} ms score {} best {} stats {:?}",
            r.states,
            r.elapsed_ms,
            r.score,
            serde_json::to_string(&r.best_move).unwrap(),
            r.stats
        );
    }
    let mut g = QGame::new(rule);
    let r = search_position(&mut g, 64, 2000, 0).unwrap();
    eprintln!(
        "search 2s: depth {} states {} nps {} score {} best {}",
        r.completed_depth,
        r.states,
        r.nps,
        r.score,
        serde_json::to_string(&r.best_move).unwrap()
    );
}

#[test]
#[ignore]
fn quantum_qsearch_size() {
    let rule = rule_by_id(108).unwrap();
    let root = QPosition::start(rule);
    let mut total = 0;
    for (i, mv) in root.moves().into_iter().enumerate().take(12) {
        let mut s = search::Searcher::new(100_000, 0, None);
        s.push_root(root.play_unchecked(mv));
        let v = s.qsearch_root();
        total += s.nodes;
        eprintln!(
            "move {i} {} -> q nodes {} value {v}",
            serde_json::to_string(&mv).unwrap(),
            s.nodes
        );
    }
    eprintln!("total {total}");
}

/// Self-play smoke test over every rule: no panics (debug asserts on), and
/// games end by king capture or the ply cap. Prints outcomes.
#[test]
#[ignore]
fn quantum_self_play() {
    let nodes: u32 = std::env::var("QUANTUM_SELFPLAY_NODES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);
    let mut wins = [0; 2];
    let mut capped = 0;
    let mut total_plies = 0;
    let only: Option<u32> = std::env::var("QUANTUM_SELFPLAY_RULE")
        .ok()
        .and_then(|s| s.parse().ok());
    let verbose = std::env::var("QUANTUM_SELFPLAY_VERBOSE").is_ok();
    for (gi, r) in RULES.iter().enumerate() {
        if only.is_some_and(|id| id != r.id) {
            continue;
        }
        let mut g = QGame::new(r);
        let mut plies = 0;
        while g.outcome() == Outcome::ONGOING && plies < 400 {
            let res = search_position(&mut g, 64, 60_000, nodes).unwrap();
            let mv = res.best_move.expect("a move");
            if verbose {
                let p = g.current();
                let mover = if mv.is_drop() {
                    mv.drop_mask
                } else {
                    p.pieces[p.cells[mv.from as usize] as usize].mask
                };
                let target = if mv.is_drop() || p.cells[mv.to as usize] == 0xff {
                    0
                } else {
                    p.pieces[p.cells[mv.to as usize] as usize].mask
                };
                eprintln!(
                    "  {plies}: {} mover {:?} captures {:?} depth {} score {} kc {:?}",
                    serde_json::to_string(&mv).unwrap(),
                    kinds_to_names(mover),
                    kinds_to_names(target),
                    res.completed_depth,
                    res.score,
                    [p.king_candidates(0), p.king_candidates(1)]
                );
            }
            g.play(mv).unwrap();
            plies += 1;
        }
        total_plies += plies;
        match g.outcome().winner {
            Some(w) => wins[w as usize] += 1,
            None => capped += 1,
        }
        eprintln!(
            "game {gi} rule {} plies {plies} outcome {:?}",
            r.id,
            g.outcome()
        );
    }
    eprintln!("wins {wins:?} capped/draw {capped} total plies {total_plies}");
}

#[test]
fn fourfold_repetition_is_a_draw() {
    let rule = rule_by_id(108).unwrap();
    let mut g = QGame::new(rule);
    // Shuffle two pieces back and forth as kings/golds (one square sideways).
    let parse = |s: &str| serde_json::from_str::<QMove>(s).unwrap();
    let cycle = [
        parse(r#"{"schemaVersion":1,"from":[1,9],"to":[1,8],"promotion":false}"#),
        parse(r#"{"schemaVersion":1,"from":[9,1],"to":[9,2],"promotion":false}"#),
        parse(r#"{"schemaVersion":1,"from":[1,8],"to":[1,9],"promotion":false}"#),
        parse(r#"{"schemaVersion":1,"from":[9,2],"to":[9,1],"promotion":false}"#),
    ];
    let mut plies = 0;
    while g.outcome() == Outcome::ONGOING {
        g.play(cycle[plies % 4]).unwrap();
        plies += 1;
        assert!(plies <= 20);
    }
    assert_eq!(g.outcome(), Outcome::DRAW);
    // The first round trip collapses both pieces, so the start position
    // never recurs; the position after ply 4 recurs at plies 8, 12 and 16.
    assert_eq!(g.history.len(), 17);
}

/// A float QNN1 network with random weights (l1 32, l2 and l3 8).
fn random_qnn1(seed: u64) -> Vec<u8> {
    let (l1, l2, l3) = (32usize, 8usize, 8usize);
    let mut rng = nnue::Rng(seed);
    let mut uniform = |a: f32| (rng.below(1 << 20) as f32 / (1 << 20) as f32 * 2. - 1.) * a;
    let mut out = b"QNN1".to_vec();
    for v in [nnue::FEATURES, l1, l2, l3] {
        out.extend_from_slice(&(v as u32).to_le_bytes());
    }
    out.extend_from_slice(&600f32.to_le_bytes());
    let layers = [
        (nnue::FEATURES * l1, 0.15),
        (l1, 0.5),
        (l2 * 2 * l1, 0.3),
        (l2, 0.3),
        (l3 * l2, 0.5),
        (l3, 0.3),
        (l3, 1.0),
        (1, 0.2),
    ];
    for (n, a) in layers {
        for _ in 0..n {
            out.extend_from_slice(&uniform(a).to_le_bytes());
        }
    }
    out
}

#[test]
fn nnue_update_matches_refresh_and_formats_agree() {
    let net = QNnue::from_bytes(&random_qnn1(1)).unwrap();
    let qnq = net.to_qnq1();
    let reread = QNnue::from_bytes(&qnq).unwrap().with_scalar_kernel();
    assert_eq!(reread.to_qnq1(), qnq);
    let mut rng = nnue::Rng(7);
    let mut scratch = vec![0i8; nnue::FEATURES];
    let mut evals = std::collections::BTreeSet::new();
    for _ in 0..12 {
        let mut p = QPosition::start(rule_by_id(108).unwrap());
        let mut st = nnue::NnueState::default();
        net.refresh(&p, &mut st);
        for _ in 0..150 {
            let moves = p.moves();
            if moves.is_empty() {
                break;
            }
            let child = p.play_unchecked(moves[rng.below(moves.len() as u64) as usize]);
            let mut inc = nnue::NnueState::default();
            net.update(&st, &child, &mut inc, &mut scratch);
            let mut full = nnue::NnueState::default();
            reread.refresh(&child, &mut full);
            assert_eq!(inc.acc, full.acc);
            assert!(scratch.iter().all(|&x| x == 0));
            let e = net.output(&inc, child.side);
            assert_eq!(e, reread.output(&full, child.side));
            evals.insert(e);
            p = child;
            st = inc;
        }
    }
    // The random network is not constant, so the comparison means something.
    assert!(evals.len() > 20, "{evals:?}");
}
