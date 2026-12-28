//! The networks of Chu shogi: Minase's, or a small one of Haitaka's own.
use haitaka::extended::compiled::{MinaseNnue, search_json_with_nnue};

pub enum ChuNnue {
    Minase(MinaseNnue),
    #[cfg(feature = "classical-nnue")]
    Small(crate::ClassicalNnue),
}

impl ChuNnue {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        #[cfg(feature = "classical-nnue")]
        if let Ok(model) = crate::ClassicalNnue::from_bytes(bytes) {
            return Ok(Self::Small(model));
        }
        MinaseNnue::from_bytes(bytes).map(Self::Minase)
    }

    /// The Minase file format, or the description stored in a small network.
    pub fn description(&self) -> &str {
        match self {
            Self::Minase(model) => model.format(),
            #[cfg(feature = "classical-nnue")]
            Self::Small(model) => model.description(),
        }
    }

    pub fn search_json(
        &self,
        position: &str,
        depth: u8,
        timeout_ms: u32,
        node_budget: u32,
    ) -> Result<String, String> {
        match self {
            Self::Minase(model) => {
                search_json_with_nnue(position, depth, timeout_ms, node_budget, model)
            }
            #[cfg(feature = "classical-nnue")]
            Self::Small(model) => model.search_json(position, depth, timeout_ms, node_budget),
        }
    }
}
