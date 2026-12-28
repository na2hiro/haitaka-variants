//! Extended builds export the explicit JSON protocol. Ordinary Rust APIs
//! remain available to legacy native consumers, but are not exposed to JS.
use haitaka::extended::compiled as core;
#[cfg(any(
    feature = "chushogi",
    feature = "classical-nnue",
    feature = "four-player"
))]
use std::sync::{Arc, RwLock};
use wasm_bindgen::prelude::*;

#[cfg(feature = "quantum")]
use std::sync::{Arc, RwLock};
#[cfg(feature = "quantum")]
static QUANTUM_NNUE: RwLock<Option<Arc<core::QNnue>>> = RwLock::new(None);
#[cfg(feature = "chushogi")]
static CHU_NNUE: RwLock<Option<Arc<crate::ChuNnue>>> = RwLock::new(None);

#[cfg(all(
    not(feature = "chushogi"),
    any(feature = "classical-nnue", feature = "four-player")
))]
static CLASSICAL_NNUE: RwLock<Option<Arc<crate::ClassicalNnue>>> = RwLock::new(None);

fn js(result: Result<String, String>) -> Result<String, JsValue> {
    result.map_err(|e| JsValue::from_str(&e))
}
#[wasm_bindgen]
pub fn start_position_json() -> String {
    core::start_position_json()
}
#[wasm_bindgen]
pub fn validate_position_json(position: &str) -> Result<String, JsValue> {
    js(core::validate_position_json(position))
}
#[wasm_bindgen]
pub fn inspect_json(position: &str) -> Result<String, JsValue> {
    js(core::inspect_json(position))
}
#[wasm_bindgen]
pub fn legal_moves_json(position: &str) -> Result<String, JsValue> {
    js(core::legal_moves_json(position))
}
#[wasm_bindgen]
pub fn apply_move_json(position: &str, mv: &str) -> Result<String, JsValue> {
    js(core::apply_move_json(position, mv))
}
#[wasm_bindgen]
pub fn perft_json(position: &str, depth: u8) -> Result<String, JsValue> {
    js(core::perft_json(position, depth))
}
#[wasm_bindgen]
pub fn search_json(
    position: &str,
    max_depth: u8,
    timeout_ms: u32,
    node_budget: u32,
) -> Result<String, JsValue> {
    #[cfg(feature = "quantum")]
    if let Some(model) = QUANTUM_NNUE.read().unwrap().clone() {
        return js(core::search_json_with_nnue(
            position,
            max_depth,
            timeout_ms,
            node_budget,
            &model,
        ));
    }
    #[cfg(feature = "chushogi")]
    let model = CHU_NNUE.read().unwrap().clone();
    #[cfg(all(
        not(feature = "chushogi"),
        any(feature = "classical-nnue", feature = "four-player")
    ))]
    let model = CLASSICAL_NNUE.read().unwrap().clone();
    #[cfg(any(
        feature = "chushogi",
        feature = "classical-nnue",
        feature = "four-player"
    ))]
    if let Some(model) = model {
        return js(model.search_json(position, max_depth, timeout_ms, node_budget));
    }
    js(core::search_json(
        position,
        max_depth,
        timeout_ms,
        node_budget,
    ))
}
/// The move model of `search_views_json`, handcrafted until one is loaded.
#[cfg(feature = "gorimuchu")]
static MOVE_MODEL: RwLock<Option<Arc<haitaka::extended::classical::fog::Policy>>> =
    RwLock::new(None);

/// Load the model of how players in the fog move, which tells `search_views_json`
/// what the opponent may have done unseen.
#[cfg(feature = "gorimuchu")]
#[wasm_bindgen]
pub fn load_move_model(bytes: &[u8]) -> Result<(), JsValue> {
    let model = haitaka::extended::classical::fog::Policy::from_bytes(bytes)
        .map_err(|e| JsValue::from_str(&e))?;
    *MOVE_MODEL.write().unwrap() = Some(Arc::new(model));
    Ok(())
}

/// What a side sees of a complete position, as `search_views_json` takes it.
#[cfg(feature = "gorimuchu")]
#[wasm_bindgen]
pub fn view_json(position: &str, side: u8) -> Result<String, JsValue> {
    js(haitaka::extended::classical::fog::view_json(position, side))
}

/// Rank the moves of a player in the fog from the views that player was shown;
/// see `docs/gorimuchu.md`. Evaluates with the network of `load_nnue`, if any.
#[cfg(feature = "gorimuchu")]
#[wasm_bindgen]
pub fn search_views_json(request: &str) -> Result<String, JsValue> {
    use haitaka::extended::classical::fog::{FogSession, Policy};
    static SESSION: std::sync::Mutex<Option<FogSession>> = std::sync::Mutex::new(None);
    let network = CLASSICAL_NNUE.read().unwrap().clone();
    let model = MOVE_MODEL.read().unwrap().clone();
    let model = model.as_deref().unwrap_or(Policy::handcrafted());
    let mut session = SESSION.lock().unwrap();
    js(session
        .get_or_insert_default()
        .search_json(request, model, network.as_deref()))
}
/// Select the JSON search options (`none`, `all`, `recommended` for this
/// rule, or a list such as `poskey,order,lmr`) for later searches.
#[wasm_bindgen]
pub fn set_json_pruning(spec: &str) -> Result<(), JsValue> {
    let pruning = haitaka::extended::JsonPruning::parse_for(spec, Some(core::NAME))
        .map_err(|e| JsValue::from_str(&e))?;
    haitaka::extended::set_json_pruning(pruning);
    Ok(())
}
/// The current JSON search options.
#[wasm_bindgen]
pub fn json_pruning() -> String {
    haitaka::extended::json_pruning().to_string()
}
#[cfg(feature = "chushogi")]
#[wasm_bindgen]
pub fn load_nnue(bytes: &[u8]) -> Result<String, JsValue> {
    let model = crate::ChuNnue::from_bytes(bytes).map_err(|e| JsValue::from_str(&e))?;
    let description = model.description().to_string();
    *CHU_NNUE.write().unwrap() = Some(Arc::new(model));
    Ok(description)
}

/// Loads a quantum QNN1/QNR1 network and returns its description.
#[cfg(feature = "quantum")]
#[wasm_bindgen]
pub fn load_nnue(bytes: &[u8]) -> Result<String, JsValue> {
    let model = core::QNnue::from_bytes(bytes).map_err(|e| JsValue::from_str(&e))?;
    let description = model.description();
    *QUANTUM_NNUE.write().unwrap() = Some(Arc::new(model));
    Ok(description)
}

#[cfg(all(
    not(feature = "chushogi"),
    any(feature = "classical-nnue", feature = "four-player")
))]
#[wasm_bindgen]
pub fn load_nnue(bytes: &[u8]) -> Result<String, JsValue> {
    let model =
        crate::ClassicalNnue::from_bytes(bytes).map_err(|e| JsValue::from_str(&e.to_string()))?;
    let description = model.description().to_string();
    *CLASSICAL_NNUE.write().unwrap() = Some(Arc::new(model));
    Ok(description)
}

#[cfg(not(any(
    feature = "chushogi",
    feature = "classical-nnue",
    feature = "four-player",
    feature = "quantum"
)))]
#[wasm_bindgen(js_name=load_nnue)]
pub fn reject_nnue(_bytes: &[u8]) -> Result<String, JsValue> {
    Err(JsValue::from_str(
        "NNUE_UNSUPPORTED_RULESET: extended rules require handcrafted evaluation",
    ))
}
#[wasm_bindgen(js_name=load_sfnn)]
pub fn reject_sfnn(_nn: &[u8], _progress: &[u8], _arch: &str) -> Result<String, JsValue> {
    Err(JsValue::from_str(
        "SFNN_UNSUPPORTED_RULESET: extended rules require handcrafted evaluation",
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_loaders_reject_standard_models_before_reading_them() {
        assert!(
            crate::nnue::NnueModel::from_bytes(&[])
                .err()
                .unwrap()
                .to_string()
                .contains("NNUE_UNSUPPORTED_RULESET")
        );
        assert!(
            crate::sfnn::SfnnModel::from_bytes(&[], &[], "mini")
                .err()
                .unwrap()
                .to_string()
                .contains("SFNN_UNSUPPORTED_RULESET")
        );
    }
}
