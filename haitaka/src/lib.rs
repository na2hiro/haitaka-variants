//#![cfg_attr(not(any(feature = "std", test)), no_std)]
#![cfg_attr(
    not(any(feature = "variant-board", feature = "donor-category", feature = "tenjiku-mate")),
    doc = include_str!("../README.md")
)]
#![cfg_attr(
    feature = "variant-board",
    doc = "Small-board shogi, with rules selected at compile time.\n```\nuse haitaka::*;\nlet board = Board::startpos();\nassert_eq!(board.to_string(), SelectedRule::STARTPOS);\nassert_eq!(core::mem::size_of::<BitBoard>(), if Square::NUM <= 64 { 8 } else { 16 });\n```"
)]

//! # Examples
//!
//! This crate also includes some examples that illustrate the API and can be used as tools. You can find them in the
//! `examples` directory of the repository:
//!
//! - [Find Magics](https://github.com/tofutofu/haitaka/tree/main/haitaka/examples/find_magics.rs) Generates magic numbers for slider moves.
//! - [Perft](https://github.com/tofutofu/haitaka/tree/main/haitaka/examples/perft.rs) A perft implementation for Shogi.
//!
//! To run an example, clone the reposity and use one of the following commands:
//!
//! ```bash
//! cargo run --release --example find_magics -- --verbose
//! cargo run --release --example perft -- 3
//! ```

#[cfg(any(
    all(
        feature = "annan",
        any(
            feature = "anhoku",
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "anhoku",
        any(
            feature = "antouzai",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "antouzai",
        any(
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "taimen",
        any(
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "haimen",
        any(
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "neko",
        any(
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "nekoneko",
        any(
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "yokoneko",
        any(
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku",
            feature = "anki"
        )
    ),
    all(
        feature = "yokonekoneko",
        any(feature = "tenkyo", feature = "tenjiku", feature = "anki")
    ),
    all(feature = "tenkyo", any(feature = "tenjiku", feature = "anki")),
    all(feature = "tenjiku", feature = "anki"),
))]
compile_error!("variant rule features are mutually exclusive");

#[cfg(all(
    feature = "donor-category",
    not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    ))
))]
compile_error!("donor-category is internal; enable one concrete donor feature instead");

#[cfg(all(
    feature = "win-condition-category",
    not(any(
        feature = "oute",
        feature = "sanmaime",
        feature = "inochinotokin",
        feature = "shihonkangen",
        feature = "ningenshogi",
        feature = "tennouzan",
        feature = "tesushogi",
        feature = "tensuu",
        feature = "suika"
    ))
))]
compile_error!("win-condition-category is internal; enable a concrete win condition instead");

#[cfg(all(
    feature = "king-constraint-category",
    not(any(feature = "igyoku", feature = "hitomasuou"))
))]
compile_error!("king-constraint-category is internal; enable a concrete king constraint instead");

#[cfg(all(feature = "igyoku", feature = "hitomasuou"))]
compile_error!("igyoku and hitomasuou are mutually exclusive");

use haitaka_types::*;

pub use bitboard::*;
pub use color::*;
pub use dfpn::*;
pub use file::*;
pub use haitaka_types::{
    BOARD_HEIGHT, BOARD_WIDTH, BoardGeometry, RuleSpec, SelectedGeometry, SelectedRule,
    fixed_bitboard, geometry, packed_coordinates,
};
pub use history::*;
pub use piece::*;
pub use rank::*;
pub use shogi_move::*;
pub use sliders::*;
pub use square::*;

#[cfg_attr(feature = "compact-board", path = "small_attacks.rs")]
pub mod attacks;
pub mod board;
pub mod dfpn;
pub mod history;
/// Integer affine kernels (scalar, AVX2, NEON, Wasm SIMD) shared by the
/// NNUE evaluators.
#[doc(hidden)]
pub mod nnue_kernels;
#[doc(hidden)]
pub mod search;
#[cfg_attr(feature = "compact-board", path = "small_slider_moves.rs")]
pub mod slider_moves;
#[cfg(all(
    feature = "donor-category",
    any(
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "anki"
    )
))]
pub mod variant_rules;

pub use attacks::*;
pub use board::*;
pub use slider_moves::*;

#[cfg(feature = "extended-rules")]
pub mod extended;

#[cfg(all(
    any(
        feature = "shoshogi",
        feature = "chushogi",
        feature = "classical-rules",
        feature = "four-player",
        feature = "quantum"
    ),
    any(
        feature = "variant-board",
        feature = "annan",
        feature = "anhoku",
        feature = "antouzai",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "tenjiku-mate",
        feature = "anki"
    )
))]
compile_error!("extended rules cannot be combined with another ruleset");
#[cfg(all(feature = "shoshogi", feature = "chushogi"))]
compile_error!("select exactly one extended ruleset");

#[cfg(feature = "extended-rules")]
const _: () = assert!(
    (cfg!(feature = "shoshogi") as u8
        + cfg!(feature = "chushogi") as u8
        + cfg!(feature = "torishogi") as u8
        + cfg!(feature = "washogi") as u8
        + cfg!(feature = "heian-dai") as u8
        + cfg!(feature = "daishogi") as u8
        + cfg!(feature = "tenjiku-dai") as u8
        + cfg!(feature = "dai-dai") as u8
        + cfg!(feature = "maka-dai-dai") as u8
        + cfg!(feature = "taishogi") as u8
        + cfg!(feature = "taikyoku") as u8
        + cfg!(feature = "kyoto") as u8
        + cfg!(feature = "kinkei-mai") as u8
        + cfg!(feature = "microshogi") as u8
        + cfg!(feature = "kyoto-minishogi") as u8
        + cfg!(feature = "narazu") as u8
        + cfg!(feature = "nifu-ari") as u8
        + cfg!(feature = "sho-kyo-left") as u8
        + cfg!(feature = "sho-kyo-right") as u8
        + cfg!(feature = "nakodo") as u8
        + cfg!(feature = "queen-king") as u8
        + cfg!(feature = "torazu-gin") as u8
        + cfg!(feature = "ai-torazu-gin") as u8
        + cfg!(feature = "zarikani") as u8
        + cfg!(feature = "zarikani-tonbo") as u8
        + cfg!(feature = "semai") as u8
        + cfg!(feature = "semmai") as u8
        + cfg!(feature = "hiroi") as u8
        + cfg!(feature = "dobutsu") as u8
        + cfg!(feature = "toruichi") as u8
        + cfg!(feature = "hisha") as u8
        + cfg!(feature = "kaku") as u8
        + cfg!(feature = "seireigi") as u8
        + cfg!(feature = "kyo-left") as u8
        + cfg!(feature = "kyo-right") as u8
        + cfg!(feature = "totsugeki") as u8
        + cfg!(feature = "ai-happokei") as u8
        + cfg!(feature = "happokei") as u8
        + cfg!(feature = "patrol") as u8
        + cfg!(feature = "lortap") as u8
        + cfg!(feature = "shishio") as u8
        + cfg!(feature = "hono-shishi") as u8
        + cfg!(feature = "nigyoku") as u8
        + cfg!(feature = "gravity") as u8
        + cfg!(feature = "coin") as u8
        + cfg!(feature = "kiruke") as u8
        + cfg!(feature = "reversi") as u8
        + cfg!(feature = "anti-kiruke") as u8
        + cfg!(feature = "donden-gaeshi") as u8
        + cfg!(feature = "underwater") as u8
        + cfg!(feature = "nuclear") as u8
        + cfg!(feature = "epoxy") as u8
        + cfg!(feature = "atomic") as u8
        + cfg!(feature = "gyaku") as u8
        + cfg!(feature = "footwork") as u8
        + cfg!(feature = "doukin") as u8
        + cfg!(feature = "shishi") as u8
        + cfg!(feature = "kanashibari") as u8
        + cfg!(feature = "madrasi") as u8
        + cfg!(feature = "cylinder") as u8
        + cfg!(feature = "reflect") as u8
        + cfg!(feature = "donut") as u8
        + cfg!(feature = "diamond") as u8
        + cfg!(feature = "rensa") as u8
        + cfg!(feature = "checker-shogi") as u8
        + cfg!(feature = "naname") as u8
        + cfg!(feature = "rokuroku") as u8
        + cfg!(feature = "fuseki") as u8
        + cfg!(feature = "shibori") as u8
        + cfg!(feature = "taihou") as u8
        + cfg!(feature = "xiangqi") as u8
        + cfg!(feature = "mini-xiangqi-1") as u8
        + cfg!(feature = "mini-xiangqi-2") as u8
        + cfg!(feature = "mini-xiangqi-3") as u8
        + cfg!(feature = "hasamishogi") as u8
        + cfg!(feature = "hasami-tenbin-hashiotoshi") as u8
        + cfg!(feature = "nitesashishogi") as u8
        + cfg!(feature = "volleyball") as u8
        + cfg!(feature = "alice") as u8
        + cfg!(feature = "speed") as u8
        + cfg!(feature = "tokoyo") as u8
        + cfg!(feature = "hanno") as u8
        + cfg!(feature = "duck") as u8
        + cfg!(feature = "shogi-vs-chess") as u8
        + cfg!(feature = "shogi-vs-go") as u8
        + cfg!(feature = "kokose") as u8
        + cfg!(feature = "all-in") as u8
        + cfg!(feature = "shogi-3d") as u8
        + cfg!(feature = "minishogi-3d") as u8
        + cfg!(feature = "kerorinmura") as u8
        + cfg!(feature = "medamagaeru") as u8
        + cfg!(feature = "yonin-shogi") as u8
        + cfg!(feature = "yonin-doubles") as u8
        + cfg!(feature = "yonin-true-doubles") as u8
        + cfg!(feature = "goban-yonin-shogi") as u8
        + cfg!(feature = "yonin-medamagaeru") as u8
        + cfg!(feature = "random-shogi") as u8
        + cfg!(feature = "gorimuchu") as u8
        + cfg!(feature = "quantum") as u8)
        <= 1,
    "select exactly one extended ruleset"
);

pub mod hand_rules;

#[cfg(all(feature = "fushiyo", feature = "share"))]
compile_error!("fushiyo and share are mutually exclusive hand rules");

#[cfg(all(feature = "fushiyo", feature = "zoshoku"))]
compile_error!("fushiyo and zoshoku are mutually exclusive hand rules");

#[cfg(all(feature = "fushiyo", feature = "babanuki"))]
compile_error!("fushiyo and babanuki are mutually exclusive hand rules");

#[cfg(all(feature = "fushiyo", feature = "suika"))]
compile_error!("fushiyo and suika are mutually exclusive hand rules");

#[cfg(all(feature = "share", feature = "zoshoku"))]
compile_error!("share and zoshoku are mutually exclusive hand rules");

#[cfg(all(feature = "share", feature = "babanuki"))]
compile_error!("share and babanuki are mutually exclusive hand rules");

#[cfg(all(feature = "share", feature = "suika"))]
compile_error!("share and suika are mutually exclusive hand rules");

#[cfg(all(feature = "zoshoku", feature = "babanuki"))]
compile_error!("zoshoku and babanuki are mutually exclusive hand rules");

#[cfg(all(feature = "zoshoku", feature = "suika"))]
compile_error!("zoshoku and suika are mutually exclusive hand rules");

#[cfg(all(feature = "babanuki", feature = "suika"))]
compile_error!("babanuki and suika are mutually exclusive hand rules");

#[cfg(all(
    feature = "hand-category",
    not(any(
        feature = "nakamaware",
        feature = "fushiyo",
        feature = "share",
        feature = "zoshoku",
        feature = "babanuki",
        feature = "tensuu",
        feature = "suika"
    ))
))]
compile_error!("hand-category is internal; select a concrete rule");
