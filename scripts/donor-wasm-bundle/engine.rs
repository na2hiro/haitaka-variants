use wasm_bindgen::prelude::*;

macro_rules! sessions {
    ($($feature:literal $rule:ident $variant:ident $id:literal $sfnn:literal),+ $(,)?) => {
        enum Session {
            $(#[cfg(feature = $feature)]
            $variant(Option<$rule::UsiSession>),)+
        }

        impl Session {
            fn new(rule_id: u32) -> Result<Self, JsValue> {
                match rule_id {
                    $(#[cfg(feature = $feature)]
                    $id => Ok(Self::$variant(None)),)+
                    _ => Err(JsValue::from_str("unsupported donor rule ID")),
                }
            }

            #[cfg(feature = "sfnn-loader")]
            fn load_sfnn(&self, nn: &[u8], progress: &[u8], arch: &str) -> Result<String, JsValue> {
                match self {
                    $(#[cfg(feature = $feature)]
                    Self::$variant(_) if $sfnn => $rule::load_sfnn(nn, progress, arch),)+
                    _ => Err(JsValue::from_str("SFNN is not supported for this rule")),
                }
            }
        }

        macro_rules! dispatch {
            ($session:expr, $engine:pat, $module:ident => $body:expr) => {
                match $session {
                    $(#[cfg(feature = $feature)]
                    Session::$variant($engine) => {
                        use $rule as $module;
                        $body
                    },)+
                }
            };
        }
    };
}

include!("sessions.rs");

#[wasm_bindgen]
pub struct DonorEngine {
    session: Session,
}

#[wasm_bindgen]
impl DonorEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(rule_id: u32) -> Result<DonorEngine, JsValue> {
        Ok(Self {
            session: Session::new(rule_id)?,
        })
    }

    pub fn send(&mut self, line: &str) -> js_sys::Array {
        dispatch!(&mut self.session, session, rule => session
            .get_or_insert_with(rule::bundle_usi_session)
            .handle_line(line))
        .into_iter()
        .map(JsValue::from)
        .collect()
    }

    pub fn load_nnue(&self, bytes: &[u8]) -> Result<String, JsValue> {
        dispatch!(&self.session, _, rule => rule::load_nnue(bytes))
    }

    #[cfg(feature = "sfnn-loader")]
    pub fn load_sfnn(&self, nn: &[u8], progress: &[u8], arch: &str) -> Result<String, JsValue> {
        self.session.load_sfnn(nn, progress, arch)
    }

    /// Select the rule's selective search, e.g. "recommended". Like the loaded
    /// evaluator, it lives in the rule's slot of this Wasm instance.
    pub fn set_pruning(&self, spec: &str) -> Result<(), JsValue> {
        dispatch!(&self.session, _, rule => rule::set_pruning(spec))
    }

    pub fn pruning(&self) -> String {
        dispatch!(&self.session, _, rule => rule::pruning_spec())
    }

    pub fn evaluate_nnue(&self, sfen: &str) -> Result<i32, JsValue> {
        dispatch!(&self.session, _, rule => rule::evaluate_nnue(sfen))
    }

    pub fn search(&self, sfen: &str, depth: u8) -> Result<JsValue, JsValue> {
        dispatch!(&self.session, _, rule => rule::bundle_search(sfen, depth))
    }

    pub fn search_iterative_deepening(
        &self,
        sfen: &str,
        depth: u8,
        timeout_ms: u32,
    ) -> Result<JsValue, JsValue> {
        dispatch!(&self.session, _, rule => rule::bundle_search_iterative(sfen, depth, timeout_ms))
    }

    pub fn perft(&self, sfen: &str, depth: u8) -> Result<JsValue, JsValue> {
        dispatch!(&self.session, _, rule => rule::bundle_perft(sfen, depth))
    }
}
