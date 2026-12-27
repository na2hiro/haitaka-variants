use super::compiled::{RULE_ID, legal_moves_json, start_position_json};
use serde_json::{Value, json};

const INTERMEDIARIES: &[&str] = if matches!(RULE_ID, 59 | 60) {
    &["aa"]
} else {
    &["aa", "cq"]
};

fn moves(extra: &[([u16; 2], &str, u8)]) -> Vec<Value> {
    let mut request: Value = serde_json::from_str(&start_position_json()).unwrap();
    let royal = if matches!(RULE_ID, 63 | 64) {
        "cg"
    } else {
        "ah"
    };
    let pieces: Vec<_> = [([12, 12], royal, 0), ([12, 1], royal, 1)]
        .into_iter()
        .chain(extra.iter().copied())
        .map(|(at, piece, color)| json!({ "at": at, "piece": piece, "color": color }))
        .collect();
    request["position"]["pieces"] = json!(pieces);
    request["history"] = Value::Null;
    serde_json::from_str(&legal_moves_json(&request.to_string()).unwrap()).unwrap()
}

fn has_path(moves: &[Value], from: [u16; 2], path: &[[u16; 2]]) -> bool {
    let (from, path) = (json!(from), json!(path));
    moves
        .iter()
        .any(|mv| mv["from"] == from && mv["path"] == path)
}

#[test]
fn lion_can_capture_from_starting_adjacency_on_either_step() {
    let moves = moves(&[
        ([8, 8], "bl", 0),
        ([7, 8], "bl", 1),
        ([8, 7], "aa", 1),
        ([6, 8], "ae", 1),
    ]);
    for path in [&[[7, 8]][..], &[[8, 7], [7, 8]], &[[7, 7], [7, 8]]] {
        assert!(has_path(&moves, [8, 8], path), "{path:?}");
    }
}

#[test]
fn lion_cannot_capture_through_a_pawn_or_go_between_that_hides_a_defender() {
    for &piece in INTERMEDIARIES {
        let moves = moves(&[
            ([8, 8], "bl", 0),
            ([6, 6], "bl", 1),
            ([7, 7], piece, 1),
            ([10, 10], "af", 1),
        ]);
        assert!(!has_path(&moves, [8, 8], &[[7, 7], [6, 6]]), "{piece}");
        assert!(has_path(&moves, [8, 8], &[[6, 6]]), "{piece}");
    }
}

#[test]
fn a_captured_pawn_or_go_between_can_itself_defend_a_lion() {
    for &piece in INTERMEDIARIES {
        let moves = moves(&[([8, 6], "bl", 0), ([8, 8], "bl", 1), ([8, 7], piece, 1)]);
        assert!(!has_path(&moves, [8, 6], &[[8, 7], [8, 8]]), "{piece}");
    }
}
