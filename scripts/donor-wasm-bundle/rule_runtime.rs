// Compiled as part of each rule-specific library by the bundle build.
pub fn bundle_usi_session() -> UsiSession {
    let mut session = UsiSession::default();
    session.evaluation = current_evaluation_strategy();
    session
}

fn bundle_search_fields(
    best_move: &Option<String>,
    elapsed_ms: f64,
    states: f64,
    nps: f64,
) -> js_sys::Object {
    let result = js_sys::Object::new();
    set_js_property(&result, "bestMove", option_string_to_js_value(best_move));
    set_js_property(&result, "elapsedMs", elapsed_ms.into());
    set_js_property(&result, "states", states.into());
    set_js_property(&result, "nps", nps.into());
    result
}

pub fn bundle_search(sfen: &str, depth: u8) -> Result<JsValue, JsValue> {
    let result = search(sfen, depth)?;
    Ok(bundle_search_fields(
        &result.best_move,
        result.elapsed_ms(),
        result.states(),
        result.nps(),
    )
    .into())
}

pub fn bundle_search_iterative(sfen: &str, depth: u8, timeout_ms: u32) -> Result<JsValue, JsValue> {
    let result = search_iterative_deepening(sfen, depth, timeout_ms)?;
    let object = bundle_search_fields(
        &result.best_move,
        result.elapsed_ms(),
        result.states(),
        result.nps(),
    );
    set_js_property(&object, "completedDepth", result.completed_depth().into());
    set_js_property(&object, "timedOut", result.timed_out().into());
    set_js_property(&object, "iterations", result.iterations().into());
    set_js_property(&object, "dfpn", result.dfpn());
    Ok(object.into())
}

pub fn bundle_perft(sfen: &str, depth: u8) -> Result<JsValue, JsValue> {
    let result = perft(sfen, depth)?;
    let object = js_sys::Object::new();
    set_js_property(&object, "elapsedMs", result.elapsed_ms().into());
    set_js_property(&object, "nodes", result.nodes().into());
    set_js_property(&object, "nps", result.nps().into());
    Ok(object.into())
}
