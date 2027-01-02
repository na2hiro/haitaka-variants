#[cfg(any(feature = "classical-nnue", feature = "four-player"))]
pub mod classical;

use haitaka::RuleSpec;
use std::fmt;

use crate::nnue_kernels::{AffineKernel, clamp_accumulator, clipped_relu};
use haitaka::{BitBoard, Board, Color, Move, Piece, Square};
#[cfg(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko"
))]
use haitaka::{File, Rank};

const VERSION: u32 = 0x7AF32F20;
const HALFKAV2_FEATURE_SET_HASH: u32 = 0x5f234cb8;
const DONOR_SINGLE_BLOCK_HASH: u32 = 0x23627e42;
// Head hash for the king-free A block (`KingFreeA`). Serialized into every
// KingFreeA+DonorSingleEff network header; keep stable.
const KING_FREE_A_FEATURE_SET_HASH: u32 = 0x4b46_4131;
/// "KZ9A": nine own-king zones, each holding a KingFreeA block.
const KING_ZONE9_A_FEATURE_SET_HASH: u32 = 0x4b5a_3941;
// Anhoku-only V2 relation block. Keep this value stable: it is serialized into
// every HalfKAv2^+DonorReceiverPairV2 network header.
const DONOR_RECEIVER_PAIR_V2_BLOCK_HASH: u32 = 0x6d12_4a8f;
#[cfg(feature = "annan")]
const DONOR_SINGLE_ANNAN_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x9e37_79b1;
#[cfg(all(not(feature = "annan"), feature = "anhoku"))]
const DONOR_SINGLE_ANHOKU_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x3c6e_f362;
// Enemy-donor single-donor variants reuse the DonorSingleEff geometry but need
// distinct block hashes so their trained weights are never loaded by another rule.
#[cfg(feature = "taimen")]
const DONOR_SINGLE_TAIMEN_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x85eb_ca77;
#[cfg(feature = "haimen")]
const DONOR_SINGLE_HAIMEN_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0xc2b2_ae3d;
// The neko run-reflection variants reuse the DonorSingleEff geometry (one
// effective piece type per influenced square) with distinct block hashes.
#[cfg(feature = "neko")]
const DONOR_SINGLE_NEKO_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x27d4_eb2f;
#[cfg(feature = "nekoneko")]
const DONOR_SINGLE_NEKONEKO_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x1656_67b1;
#[cfg(feature = "yokoneko")]
const DONOR_SINGLE_YOKONEKO_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0xff51_afd7;
#[cfg(feature = "yokonekoneko")]
const DONOR_SINGLE_YOKONEKONEKO_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0xd728_05f1;
#[cfg(feature = "tenkyo")]
const DONOR_SINGLE_TENKYO_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0xa24b_aed5;
#[cfg(feature = "tenjiku")]
const DONOR_SINGLE_TENJIKU_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH ^ 0x9fb2_1c65;
const DONOR_PAIR_BLOCK_HASH: u32 = 0x467cdf71;
const DONOR_KNIGHT8_BLOCK_HASH: u32 = 0x3cc37189;
#[cfg(feature = "anki")]
const DONOR_KNIGHT8_ANKI_BLOCK_HASH: u32 = DONOR_KNIGHT8_BLOCK_HASH ^ 0x6a09_e667;
/// Shogitter rule ID of a plain-KingFreeA build: the selected small board, or the
/// 9x9 win-condition, King-constraint or hand rule (those share the standard
/// `SelectedRule`).
#[cfg(feature = "plain-king-free")]
const PLAIN_RULE_ID: u32 = if cfg!(any(feature = "small-board", feature = "heian")) {
    haitaka::SelectedRule::RULE_ID
} else {
    let mut id = 0u32;
    let rules: [(bool, u32); 16] = [
        (cfg!(feature = "oute"), 34),
        (cfg!(feature = "sanmaime"), 35),
        (cfg!(feature = "inochinotokin"), 152),
        (cfg!(feature = "shihonkangen"), 53),
        (cfg!(feature = "ningenshogi"), 144),
        (cfg!(feature = "tennouzan"), 172),
        (cfg!(feature = "tenjiku-mate"), 176),
        (cfg!(feature = "igyoku"), 119),
        (cfg!(feature = "hitomasuou"), 126),
        (cfg!(feature = "nakamaware"), 24),
        (cfg!(feature = "fushiyo"), 54),
        (cfg!(feature = "share"), 57),
        (cfg!(feature = "zoshoku"), 93),
        (cfg!(feature = "babanuki"), 143),
        (cfg!(feature = "tensuu"), 146),
        (cfg!(feature = "suika"), 155),
    ];
    let mut i = 0;
    while i < rules.len() {
        if rules[i].0 {
            id = id.wrapping_mul(0x0100_0193) ^ rules[i].1;
        }
        i += 1;
    }
    id
};
/// Plain KingFreeA tail (small boards and the 9x9 win-condition rules): mixes the
/// rule ID and the board size into the feature-set hash, so a net only loads into
/// the engine of its own rule.
#[cfg(feature = "plain-king-free")]
const SMALL_BOARD_BLOCK_HASH: u32 =
    0x534d_4231 ^ PLAIN_RULE_ID.wrapping_mul(0x9e37_79b1) ^ ((FILES as u32) << 8 | RANKS as u32);
/// Number of values in each perspective's feature-transformer accumulator.
///
/// NNUE files must be serialized for the same width as the runtime. The width
/// participates in the network and section hashes, so profiles fail closed
/// rather than interpreting weights with the wrong shape.
#[cfg(all(feature = "nnue-l1-256", not(feature = "nnue-l1-128")))]
pub const NNUE_TRANSFORMER_WIDTH: usize = 256;
/// Narrow profile for the small boards, whose few input rows make the
/// transformer-to-hidden affine layer the dominant evaluation cost.
#[cfg(feature = "nnue-l1-128")]
pub const NNUE_TRANSFORMER_WIDTH: usize = 128;
/// Number of values in each perspective's feature-transformer accumulator.
#[cfg(not(any(feature = "nnue-l1-256", feature = "nnue-l1-128")))]
pub const NNUE_TRANSFORMER_WIDTH: usize = 512;
/// Input width of the first affine layer after both perspectives are joined.
pub const NNUE_TRANSFORMER_OUTPUT_WIDTH: usize = NNUE_TRANSFORMER_WIDTH * 2;

const TRANSFORMED_FEATURE_DIMENSIONS: usize = NNUE_TRANSFORMER_WIDTH;
const FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS: usize = NNUE_TRANSFORMER_OUTPUT_WIDTH;
const PSQT_BUCKETS: usize = 8;
const LAYER_STACKS: usize = 8;
const HIDDEN_LAYER_1_DIMENSIONS: usize = 16;
const HIDDEN_LAYER_2_DIMENSIONS: usize = 32;
const OUTPUT_LAYER_DIMENSIONS: usize = 1;
const OUTPUT_SCALE: i32 = 16;
const WEIGHT_SCALE_BITS: u32 = 6;
/// Board size of the compiled rule (9x9 for standard and donor rules).
const FILES: usize = haitaka::BOARD_WIDTH;
const RANKS: usize = haitaka::BOARD_HEIGHT;
const SQUARES: usize = FILES * RANKS;
const POCKETS: usize = 18;
const MAX_ACTIVE_FEATURES: usize = 512;
const MAX_DELTA_FEATURES: usize = if cfg!(feature = "hand-category") {
    32
} else {
    4
};
/// Pieces on the board when nothing is in hand; the layer stack is chosen from
/// the share of it still on the board. 40 for 9x9 shogi.
const MAX_PIECES: usize = max_pieces();
/// Public for the trainer exporter, which must pick the same layer stack.
pub const NNUE_MAX_PIECES: usize = MAX_PIECES;
const PIECE_TYPE_COUNT: usize = 10;
const NON_DROP_PIECE_INDICES: usize = (2 * PIECE_TYPE_COUNT - 1) * SQUARES;
const PIECE_INDICES: usize = NON_DROP_PIECE_INDICES + 2 * (PIECE_TYPE_COUNT - 1) * POCKETS;
const HALFKAV2_REAL_FEATURES: usize = SQUARES * PIECE_INDICES;
/// King-free base block: the HalfKAv2 piece/hand rows without the oriented-king
/// offset, plus one extra plane so the two kings stay distinguishable (HalfKAv2
/// shares one king plane because the own king is implied by the offset).
const KING_FREE_ENEMY_KING_OFFSET: usize = PIECE_INDICES;
const KING_FREE_BASE_FEATURES: usize = PIECE_INDICES + SQUARES;
/// 人間将棋: one row per square and color for a piece that has not moved yet (mate
/// wins only once every remaining piece has moved). The block follows the base rows.
const UNMOVED_FEATURES: usize = if cfg!(feature = "ningenshogi") {
    Color::NUM * SQUARES
} else {
    0
};
/// Own-king zones: 3 file groups x 3 rank groups (back rank, second rank, rest).
const KING_ZONES: usize = 9;
const KING_ZONE_BASE_FEATURES: usize = KING_ZONES * KING_FREE_BASE_FEATURES;
const DONOR_SINGLE_REAL_FEATURES: usize = SQUARES * PIECE_TYPE_COUNT * Color::NUM;
const DONOR_RECEIVER_PAIR_V2_REAL_FEATURES: usize =
    SQUARES * Color::NUM * PIECE_TYPE_COUNT * PIECE_TYPE_COUNT;
const DONOR_PAIR_SLOT_COUNT: usize = 2;
const DONOR_PAIR_REAL_FEATURES: usize =
    SQUARES * PIECE_TYPE_COUNT * Color::NUM * DONOR_PAIR_SLOT_COUNT;
const DONOR_KNIGHT8_SLOT_COUNT: usize = 8;
const DONOR_KNIGHT8_REAL_FEATURES: usize =
    SQUARES * PIECE_TYPE_COUNT * Color::NUM * DONOR_KNIGHT8_SLOT_COUNT;
const PADDED_HIDDEN_LAYER_2_INPUT_DIMENSIONS: usize = 32;
const PADDED_OUTPUT_INPUT_DIMENSIONS: usize = 32;
const HAND_PIECES: [Piece; Piece::HAND_NUM] = [
    Piece::Pawn,
    Piece::Lance,
    Piece::Knight,
    Piece::Silver,
    Piece::Bishop,
    Piece::Rook,
    Piece::Gold,
];

const fn max_pieces() -> usize {
    if cfg!(any(feature = "small-board", feature = "heian")) {
        let inventory = <haitaka::SelectedRule as RuleSpec>::INVENTORY;
        let mut total = 2;
        let mut i = 0;
        while i < inventory.len() {
            total += inventory[i] as usize;
            i += 1;
        }
        total
    } else {
        40
    }
}

const fn input_slice_hash(output_dimensions: u32, offset: u32) -> u32 {
    0xEC42E90D ^ output_dimensions ^ (offset << 10)
}

const fn affine_hash(previous_hash: u32, output_dimensions: u32) -> u32 {
    let mut hash = 0xCC03DAE4u32;
    hash = hash.wrapping_add(output_dimensions);
    hash ^= previous_hash >> 1;
    hash ^= previous_hash << 31;
    hash
}

const fn clipped_relu_hash(previous_hash: u32) -> u32 {
    0x538D24C7u32.wrapping_add(previous_hash)
}

const fn output_layer_hash_for_transformer_width(transformer_width: usize) -> u32 {
    let input_layer_hash = input_slice_hash((transformer_width * 2) as u32, 0);
    let hidden_layer_1_affine_hash =
        affine_hash(input_layer_hash, HIDDEN_LAYER_1_DIMENSIONS as u32);
    let hidden_layer_1_hash = clipped_relu_hash(hidden_layer_1_affine_hash);
    let hidden_layer_2_affine_hash =
        affine_hash(hidden_layer_1_hash, HIDDEN_LAYER_2_DIMENSIONS as u32);
    let hidden_layer_2_hash = clipped_relu_hash(hidden_layer_2_affine_hash);
    affine_hash(hidden_layer_2_hash, OUTPUT_LAYER_DIMENSIONS as u32)
}

/// Serialized section hash for the affine network in the selected width profile.
pub const NNUE_OUTPUT_LAYER_HASH: u32 =
    output_layer_hash_for_transformer_width(NNUE_TRANSFORMER_WIDTH);
const OUTPUT_LAYER_HASH: u32 = NNUE_OUTPUT_LAYER_HASH;

const fn feature_transformer_hash(feature_set_hash: u32) -> u32 {
    feature_set_hash ^ FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS as u32
}

const fn composite_feature_set_hash(head: u32, tail: u32) -> u32 {
    head ^ tail.wrapping_shl(1) ^ tail.wrapping_shr(1)
}

const fn network_hash(feature_set_hash: u32) -> u32 {
    feature_transformer_hash(feature_set_hash) ^ OUTPUT_LAYER_HASH
}

#[cfg(test)]
const fn network_hash_for_transformer_width(
    feature_set_hash: u32,
    transformer_width: usize,
) -> u32 {
    feature_set_hash
        ^ (transformer_width * 2) as u32
        ^ output_layer_hash_for_transformer_width(transformer_width)
}

const HALFKAV2_NETWORK_HASH: u32 = network_hash(HALFKAV2_FEATURE_SET_HASH);
#[cfg(feature = "annan")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_ANNAN_BLOCK_HASH;
#[cfg(feature = "anhoku")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_ANHOKU_BLOCK_HASH;
#[cfg(feature = "taimen")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_TAIMEN_BLOCK_HASH;
#[cfg(feature = "haimen")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_HAIMEN_BLOCK_HASH;
#[cfg(feature = "neko")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_NEKO_BLOCK_HASH;
#[cfg(feature = "nekoneko")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_NEKONEKO_BLOCK_HASH;
#[cfg(feature = "yokoneko")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_YOKONEKO_BLOCK_HASH;
#[cfg(feature = "yokonekoneko")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_YOKONEKONEKO_BLOCK_HASH;
#[cfg(feature = "tenkyo")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_TENKYO_BLOCK_HASH;
#[cfg(feature = "tenjiku")]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_TENJIKU_BLOCK_HASH;
#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku"
)))]
const DONOR_SINGLE_MODE_BLOCK_HASH: u32 = DONOR_SINGLE_BLOCK_HASH;
const HALFKAV2_DONOR_SINGLE_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(HALFKAV2_FEATURE_SET_HASH, DONOR_SINGLE_MODE_BLOCK_HASH);
const KING_FREE_A_DONOR_SINGLE_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(KING_FREE_A_FEATURE_SET_HASH, DONOR_SINGLE_MODE_BLOCK_HASH);
const KING_ZONE9_A_DONOR_SINGLE_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(KING_ZONE9_A_FEATURE_SET_HASH, DONOR_SINGLE_MODE_BLOCK_HASH);
const HALFKAV2_DONOR_RECEIVER_PAIR_V2_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(HALFKAV2_FEATURE_SET_HASH, DONOR_RECEIVER_PAIR_V2_BLOCK_HASH);
const HALFKAV2_DONOR_PAIR_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(HALFKAV2_FEATURE_SET_HASH, DONOR_PAIR_BLOCK_HASH);
#[cfg(feature = "anki")]
const DONOR_KNIGHT8_MODE_BLOCK_HASH: u32 = DONOR_KNIGHT8_ANKI_BLOCK_HASH;
#[cfg(not(feature = "anki"))]
const DONOR_KNIGHT8_MODE_BLOCK_HASH: u32 = DONOR_KNIGHT8_BLOCK_HASH;
const HALFKAV2_DONOR_KNIGHT8_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(HALFKAV2_FEATURE_SET_HASH, DONOR_KNIGHT8_MODE_BLOCK_HASH);
const HALFKAV2_DONOR_SINGLE_NETWORK_HASH: u32 =
    network_hash(HALFKAV2_DONOR_SINGLE_FEATURE_SET_HASH);
#[cfg(feature = "plain-king-free")]
const KING_FREE_A_SMALL_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(KING_FREE_A_FEATURE_SET_HASH, SMALL_BOARD_BLOCK_HASH);
// Never matched outside plain-KingFreeA builds (the family is unsupported there).
#[cfg(not(feature = "plain-king-free"))]
const KING_FREE_A_SMALL_FEATURE_SET_HASH: u32 = 0;
#[cfg(feature = "plain-king-free")]
const KING_FREE_A_SMALL_NETWORK_HASH: u32 = network_hash(KING_FREE_A_SMALL_FEATURE_SET_HASH);
#[cfg_attr(
    not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku"
    )),
    allow(dead_code)
)]
const KING_FREE_A_DONOR_SINGLE_NETWORK_HASH: u32 =
    network_hash(KING_FREE_A_DONOR_SINGLE_FEATURE_SET_HASH);
#[cfg_attr(not(feature = "anhoku"), allow(dead_code))]
const KING_ZONE9_A_DONOR_SINGLE_NETWORK_HASH: u32 =
    network_hash(KING_ZONE9_A_DONOR_SINGLE_FEATURE_SET_HASH);
const HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH: u32 =
    network_hash(HALFKAV2_DONOR_RECEIVER_PAIR_V2_FEATURE_SET_HASH);
const HALFKAV2_DONOR_PAIR_NETWORK_HASH: u32 = network_hash(HALFKAV2_DONOR_PAIR_FEATURE_SET_HASH);
const HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH: u32 =
    network_hash(HALFKAV2_DONOR_KNIGHT8_FEATURE_SET_HASH);
const KING_FREE_A_DONOR_PAIR_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(KING_FREE_A_FEATURE_SET_HASH, DONOR_PAIR_BLOCK_HASH);
const KING_FREE_A_DONOR_KNIGHT8_FEATURE_SET_HASH: u32 =
    composite_feature_set_hash(KING_FREE_A_FEATURE_SET_HASH, DONOR_KNIGHT8_MODE_BLOCK_HASH);
#[cfg_attr(not(feature = "antouzai"), allow(dead_code))]
const KING_FREE_A_DONOR_PAIR_NETWORK_HASH: u32 =
    network_hash(KING_FREE_A_DONOR_PAIR_FEATURE_SET_HASH);
#[cfg_attr(not(feature = "anki"), allow(dead_code))]
const KING_FREE_A_DONOR_KNIGHT8_NETWORK_HASH: u32 =
    network_hash(KING_FREE_A_DONOR_KNIGHT8_FEATURE_SET_HASH);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
enum FeatureFamily {
    HalfKAv2,
    HalfKAv2DonorSingle,
    HalfKAv2DonorReceiverPairV2,
    HalfKAv2DonorPair,
    HalfKAv2DonorKnight8,
    KingFreeADonorSingle,
    KingZone9ADonorSingle,
    KingFreeADonorPair,
    KingFreeADonorKnight8,
    /// KingFreeA without a donor block (sized to the board of a small rule).
    KingFreeA,
}

impl FeatureFamily {
    fn name(self) -> &'static str {
        match self {
            FeatureFamily::HalfKAv2 => "HalfKAv2^",
            FeatureFamily::HalfKAv2DonorSingle => DONOR_SINGLE_FEATURE_NAME,
            FeatureFamily::HalfKAv2DonorReceiverPairV2 => DONOR_RECEIVER_PAIR_V2_FEATURE_NAME,
            FeatureFamily::HalfKAv2DonorPair => "HalfKAv2^+DonorPairSlots",
            FeatureFamily::HalfKAv2DonorKnight8 => "HalfKAv2^+DonorKnight8Slots",
            FeatureFamily::KingFreeADonorSingle => KING_FREE_A_DONOR_SINGLE_FEATURE_NAME,
            FeatureFamily::KingZone9ADonorSingle => KING_ZONE9_A_DONOR_SINGLE_FEATURE_NAME,
            FeatureFamily::KingFreeADonorPair => KING_FREE_A_DONOR_PAIR_FEATURE_NAME,
            FeatureFamily::KingFreeADonorKnight8 => KING_FREE_A_DONOR_KNIGHT8_FEATURE_NAME,
            FeatureFamily::KingFreeA => KING_FREE_A_FEATURE_NAME,
        }
    }

    fn from_network_hash(hash: u32) -> Option<Self> {
        match hash {
            HALFKAV2_NETWORK_HASH => Some(Self::HalfKAv2),
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku"
            ))]
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH => Some(Self::HalfKAv2DonorSingle),
            #[cfg(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku"
            ))]
            KING_FREE_A_DONOR_SINGLE_NETWORK_HASH => Some(Self::KingFreeADonorSingle),
            #[cfg(feature = "anhoku")]
            KING_ZONE9_A_DONOR_SINGLE_NETWORK_HASH => Some(Self::KingZone9ADonorSingle),
            #[cfg(feature = "anhoku")]
            HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH => Some(Self::HalfKAv2DonorReceiverPairV2),
            HALFKAV2_DONOR_PAIR_NETWORK_HASH => Some(Self::HalfKAv2DonorPair),
            #[cfg(feature = "antouzai")]
            KING_FREE_A_DONOR_PAIR_NETWORK_HASH => Some(Self::KingFreeADonorPair),
            #[cfg(feature = "anki")]
            KING_FREE_A_DONOR_KNIGHT8_NETWORK_HASH => Some(Self::KingFreeADonorKnight8),
            #[cfg(feature = "anki")]
            HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH => Some(Self::HalfKAv2DonorKnight8),
            #[cfg(feature = "plain-king-free")]
            KING_FREE_A_SMALL_NETWORK_HASH => Some(Self::KingFreeA),
            _ => None,
        }
    }

    const fn feature_set_hash(self) -> u32 {
        match self {
            Self::HalfKAv2 => HALFKAV2_FEATURE_SET_HASH,
            Self::HalfKAv2DonorSingle => HALFKAV2_DONOR_SINGLE_FEATURE_SET_HASH,
            Self::HalfKAv2DonorReceiverPairV2 => HALFKAV2_DONOR_RECEIVER_PAIR_V2_FEATURE_SET_HASH,
            Self::HalfKAv2DonorPair => HALFKAV2_DONOR_PAIR_FEATURE_SET_HASH,
            Self::HalfKAv2DonorKnight8 => HALFKAV2_DONOR_KNIGHT8_FEATURE_SET_HASH,
            Self::KingFreeADonorSingle => KING_FREE_A_DONOR_SINGLE_FEATURE_SET_HASH,
            Self::KingZone9ADonorSingle => KING_ZONE9_A_DONOR_SINGLE_FEATURE_SET_HASH,
            Self::KingFreeADonorPair => KING_FREE_A_DONOR_PAIR_FEATURE_SET_HASH,
            Self::KingFreeADonorKnight8 => KING_FREE_A_DONOR_KNIGHT8_FEATURE_SET_HASH,
            Self::KingFreeA => KING_FREE_A_SMALL_FEATURE_SET_HASH,
        }
    }

    const fn feature_transformer_hash(self) -> u32 {
        feature_transformer_hash(self.feature_set_hash())
    }

    const fn num_real_features(self) -> usize {
        match self {
            Self::HalfKAv2 => HALFKAV2_REAL_FEATURES,
            Self::HalfKAv2DonorSingle => HALFKAV2_REAL_FEATURES + DONOR_SINGLE_REAL_FEATURES,
            Self::HalfKAv2DonorReceiverPairV2 => {
                HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES
            }
            Self::HalfKAv2DonorPair => HALFKAV2_REAL_FEATURES + DONOR_PAIR_REAL_FEATURES,
            Self::HalfKAv2DonorKnight8 => HALFKAV2_REAL_FEATURES + DONOR_KNIGHT8_REAL_FEATURES,
            Self::KingFreeADonorSingle => KING_FREE_BASE_FEATURES + DONOR_SINGLE_REAL_FEATURES,
            Self::KingZone9ADonorSingle => KING_ZONE_BASE_FEATURES + DONOR_SINGLE_REAL_FEATURES,
            Self::KingFreeADonorPair => KING_FREE_BASE_FEATURES + DONOR_PAIR_REAL_FEATURES,
            Self::KingFreeADonorKnight8 => KING_FREE_BASE_FEATURES + DONOR_KNIGHT8_REAL_FEATURES,
            Self::KingFreeA => KING_FREE_BASE_FEATURES + UNMOVED_FEATURES,
        }
    }

    /// First row of the donor block (end of the base block).
    const fn base_features(self) -> usize {
        match self {
            Self::KingFreeADonorSingle
            | Self::KingFreeADonorPair
            | Self::KingFreeADonorKnight8
            | Self::KingFreeA => KING_FREE_BASE_FEATURES,
            Self::KingZone9ADonorSingle => KING_ZONE_BASE_FEATURES,
            _ => HALFKAV2_REAL_FEATURES,
        }
    }

    /// Families whose base block is a KingFreeA block (own king as a piece,
    /// enemy king on its own plane), optionally repeated per own-king zone.
    const fn has_king_free_block(self) -> bool {
        matches!(
            self,
            Self::KingFreeADonorSingle
                | Self::KingZone9ADonorSingle
                | Self::KingFreeADonorPair
                | Self::KingFreeADonorKnight8
                | Self::KingFreeA
        )
    }

    const fn max_active_features(self) -> usize {
        match self {
            Self::HalfKAv2 => 128,
            Self::HalfKAv2DonorSingle => 192,
            Self::HalfKAv2DonorReceiverPairV2 => 192,
            Self::HalfKAv2DonorPair => 256,
            Self::HalfKAv2DonorKnight8 => 512,
            Self::KingFreeADonorSingle => 192,
            Self::KingZone9ADonorSingle => 192,
            Self::KingFreeADonorPair => 256,
            Self::KingFreeADonorKnight8 => 512,
            // 増殖将棋 has up to 81 pieces on the board and 18 counted copies of each
            // hand piece; 人間将棋 adds a row per unmoved piece.
            Self::KingFreeA if cfg!(feature = "zoshoku") => 512,
            Self::KingFreeA => 128,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NnueModel {
    evaluation_multiplier: i32,
    description: String,
    family: FeatureFamily,
    transformer: FeatureTransformer,
    buckets: Vec<BucketNetwork>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerspectiveAccumulator {
    king_square: Square,
    sums: [i16; TRANSFORMED_FEATURE_DIMENSIONS],
    psqt: [i32; PSQT_BUCKETS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NnuePositionState {
    perspectives: [PerspectiveAccumulator; Color::NUM],
}

/// Exact integer activation trace for the R1-B checkpoint/export/runtime gate.
///
/// This is deliberately an audit-only surface.  It exposes the values already
/// computed by the production kernels without changing the serialized format
/// or the normal evaluation path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct R1InferenceTrace {
    pub black_accumulator: [i16; TRANSFORMED_FEATURE_DIMENSIONS],
    pub white_accumulator: [i16; TRANSFORMED_FEATURE_DIMENSIONS],
    pub black_psqt: [i32; PSQT_BUCKETS],
    pub white_psqt: [i32; PSQT_BUCKETS],
    pub transformed: [u8; FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS],
    pub hidden1: [i32; HIDDEN_LAYER_1_DIMENSIONS],
    pub hidden1_relu: [u8; HIDDEN_LAYER_1_DIMENSIONS],
    pub hidden2: [i32; HIDDEN_LAYER_2_DIMENSIONS],
    pub hidden2_relu: [u8; HIDDEN_LAYER_2_DIMENSIONS],
    pub output: i32,
    pub psqt: i32,
    pub score: i32,
    pub bucket: usize,
}

/// Exact active feature rows used by the production DonorSingleEff runtime.
///
/// This is an audit surface for the R1 correctness ladder.  Indices are sorted
/// within each block so they can be compared directly with the C++ sparse
/// loader without depending on either implementation's enumeration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct R1ActiveFeatureIndices {
    pub base: Vec<usize>,
    pub donor: Vec<usize>,
}

/// In-memory row-identity sentinel network for R1-A accumulator checks.
///
/// It deliberately has no output buckets: R1-A exercises feature-transformer
/// full refreshes and incremental updates, while serialized/output parity is
/// the separate R1-B gate.
#[derive(Debug, Clone)]
pub struct R1SentinelNetwork {
    model: NnueModel,
}

pub const DONOR_SINGLE_FEATURE_NAME: &str = "HalfKAv2^+DonorSingleEff";
pub const DONOR_RECEIVER_PAIR_V2_FEATURE_NAME: &str = "HalfKAv2^+DonorReceiverPairV2";
pub const KING_FREE_A_DONOR_SINGLE_FEATURE_NAME: &str = "KingFreeA+DonorSingleEff";
/// Total rows of the KingFreeA+DonorSingleEff transformer.
pub const KING_FREE_A_DONOR_SINGLE_FEATURES: usize =
    KING_FREE_BASE_FEATURES + DONOR_SINGLE_REAL_FEATURES;
pub const KING_ZONE9_A_DONOR_SINGLE_FEATURE_NAME: &str = "KingZone9A+DonorSingleEff";
/// Total rows of the KingZone9A+DonorSingleEff transformer.
pub const KING_ZONE9_A_DONOR_SINGLE_FEATURES: usize =
    KING_ZONE_BASE_FEATURES + DONOR_SINGLE_REAL_FEATURES;
/// Rows of one zone's KingFreeA block (the trainer's shared factorizer width).
pub const KING_FREE_A_BASE_FEATURES: usize = KING_FREE_BASE_FEATURES;
pub const KING_FREE_A_DONOR_PAIR_FEATURE_NAME: &str = "KingFreeA+DonorPairSlots";
pub const KING_FREE_A_DONOR_KNIGHT8_FEATURE_NAME: &str = "KingFreeA+DonorKnight8Slots";
/// Plain KingFreeA (no donor block): the small boards and the 9x9 win-condition rules.
pub const KING_FREE_A_FEATURE_NAME: &str = "KingFreeA";

/// The KingFreeA family of this build's donor rule: the single-donor rules use
/// DonorSingleEff, Antouzai the left/right DonorPair slots and Anki the eight
/// knight slots.
#[cfg(feature = "antouzai")]
const KING_FREE_BUILD_FAMILY: FeatureFamily = FeatureFamily::KingFreeADonorPair;
#[cfg(feature = "anki")]
const KING_FREE_BUILD_FAMILY: FeatureFamily = FeatureFamily::KingFreeADonorKnight8;
#[cfg(all(feature = "plain-king-free", not(feature = "donor-category")))]
const KING_FREE_BUILD_FAMILY: FeatureFamily = FeatureFamily::KingFreeA;
#[cfg(not(any(
    feature = "antouzai",
    feature = "anki",
    all(feature = "plain-king-free", not(feature = "donor-category"))
)))]
const KING_FREE_BUILD_FAMILY: FeatureFamily = FeatureFamily::KingFreeADonorSingle;
/// Transformer rows of this build's KingFreeA family.
pub const KING_FREE_BUILD_FEATURES: usize = KING_FREE_BUILD_FAMILY.num_real_features();
/// Whether this build's donor rule has a KingFreeA family.
pub const KING_FREE_BUILD_SUPPORTED: bool = family_supported_by_build(KING_FREE_BUILD_FAMILY);

/// All active rows of one perspective for this build's KingFreeA family, in
/// production enumeration order (empty when the build has no such family).
pub fn king_free_active_feature_indices(board: &Board, perspective: Color) -> Vec<usize> {
    if !KING_FREE_BUILD_SUPPORTED {
        return Vec::new();
    }
    active_features(
        board,
        perspective,
        board.king(perspective),
        KING_FREE_BUILD_FAMILY,
    )
    .iter()
    .copied()
    .collect()
}

/// Number of real HalfKAv2 rows before the variant donor block.
pub const R1_HALFKAV2_BASE_FEATURES: usize = HALFKAV2_REAL_FEATURES;

/// Stable construction identity for the R1-A row sentinel.
pub const R1_SENTINEL_CONSTRUCTION: &str =
    "haitaka-r1a-donor-single-row-identity-splitmix64-8x-i16-8x-i32-v1";

/// Return the exact production feature rows for one accumulator perspective.
#[cfg(feature = "anhoku")]
pub fn r1_donor_single_active_feature_indices(
    board: &Board,
    perspective: Color,
) -> R1ActiveFeatureIndices {
    let features = active_features(
        board,
        perspective,
        board.king(perspective),
        FeatureFamily::HalfKAv2DonorSingle,
    );
    let mut base = Vec::new();
    let mut donor = Vec::new();
    for &index in features.iter() {
        if index < HALFKAV2_REAL_FEATURES {
            base.push(index);
        } else {
            donor.push(index);
        }
    }
    base.sort_unstable();
    donor.sort_unstable();
    R1ActiveFeatureIndices { base, donor }
}

/// All active rows of one perspective for the king-free small-net family
/// (`KingFreeA+DonorSingleEff`), in production enumeration order. Used by the
/// CPU trainer's feature exporter so training and runtime share one geometry.
#[cfg(any(
    feature = "annan",
    feature = "anhoku",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku"
))]
pub fn king_free_donor_single_active_feature_indices(
    board: &Board,
    perspective: Color,
) -> Vec<usize> {
    let family = FeatureFamily::KingFreeADonorSingle;
    active_features(board, perspective, board.king(perspective), family)
        .iter()
        .copied()
        .collect()
}

/// Active rows of the KingZone9A+DonorSingleEff family for one perspective.
#[cfg(feature = "anhoku")]
pub fn king_zone9_donor_single_active_feature_indices(
    board: &Board,
    perspective: Color,
) -> Vec<usize> {
    let family = FeatureFamily::KingZone9ADonorSingle;
    active_features(board, perspective, board.king(perspective), family)
        .iter()
        .copied()
        .collect()
}

#[cfg(not(feature = "anhoku"))]
pub fn king_zone9_donor_single_active_feature_indices(
    _board: &Board,
    _perspective: Color,
) -> Vec<usize> {
    Vec::new()
}

#[cfg(not(any(
    feature = "annan",
    feature = "anhoku",
    feature = "taimen",
    feature = "haimen",
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo",
    feature = "tenjiku"
)))]
pub fn king_free_donor_single_active_feature_indices(
    _board: &Board,
    _perspective: Color,
) -> Vec<usize> {
    Vec::new()
}

#[cfg(not(feature = "anhoku"))]
pub fn r1_donor_single_active_feature_indices(
    _board: &Board,
    _perspective: Color,
) -> R1ActiveFeatureIndices {
    R1ActiveFeatureIndices {
        base: Vec::new(),
        donor: Vec::new(),
    }
}

impl R1SentinelNetwork {
    /// Construct a bounded sentinel in which every row contributes eight
    /// independent deterministic signatures to both accumulator arrays.
    #[cfg(feature = "anhoku")]
    pub fn donor_single() -> Self {
        let family = FeatureFamily::HalfKAv2DonorSingle;
        let num_features = family.num_real_features();
        let mut weights = vec![0i16; TRANSFORMED_FEATURE_DIMENSIONS * num_features];
        let mut psqt_weights = vec![0i32; PSQT_BUCKETS * num_features];
        for row in 0..num_features {
            for dimension in 0..8 {
                let signature = r1_sentinel_mix(
                    0x5241_5749_3136_0000 ^ (row as u64) ^ ((dimension as u64) << 48),
                );
                weights[row * TRANSFORMED_FEATURE_DIMENSIONS + dimension] =
                    (signature % 63) as i16 - 31;
                let psqt_signature = r1_sentinel_mix(
                    0x5241_5749_3332_0000 ^ (row as u64) ^ ((dimension as u64) << 48),
                );
                psqt_weights[row * PSQT_BUCKETS + dimension] =
                    (psqt_signature % 131_071) as i32 - 65_535;
            }
        }
        let biases = (0..TRANSFORMED_FEATURE_DIMENSIONS)
            .map(|dimension| (r1_sentinel_mix(0x4249_4153 ^ dimension as u64) % 31) as i16 - 15)
            .collect();
        Self {
            model: NnueModel {
                evaluation_multiplier: 1,
                description: R1_SENTINEL_CONSTRUCTION.to_string(),
                family,
                transformer: FeatureTransformer {
                    biases,
                    weights,
                    psqt_weights,
                },
                buckets: Vec::new(),
            },
        }
    }

    pub fn build_position_state_full(&self, board: &Board) -> NnuePositionState {
        self.model.build_position_state_full(board)
    }

    pub fn apply_move(
        &self,
        parent_board: &Board,
        child_board: &Board,
        parent_state: &NnuePositionState,
        mv: Move,
    ) -> NnuePositionState {
        self.model
            .apply_move(parent_board, child_board, parent_state, mv)
    }
}

fn r1_sentinel_mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DonorReceiverPairV2Stats {
    pub v1_real_features: usize,
    pub v2_real_features: usize,
    pub feature_increase_percent_x100: usize,
}

/// Stable audit description of one Anhoku DonorReceiverPairV2 activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DonorReceiverPairV2Row {
    pub index: usize,
    pub oriented_square: usize,
    pub relative_color: usize,
    pub receiver_type: usize,
    pub effective_type: usize,
}

/// Quantized production parameters for the 16,200-row V2 relation block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DonorReceiverPairV2QuantizedRows {
    pub transformer_dimensions: usize,
    pub psqt_dimensions: usize,
    pub transformer: Vec<i16>,
    pub psqt: Vec<i32>,
}

pub const fn donor_receiver_pair_v2_stats() -> DonorReceiverPairV2Stats {
    let v1 = HALFKAV2_REAL_FEATURES + DONOR_SINGLE_REAL_FEATURES;
    let v2 = HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES;
    DonorReceiverPairV2Stats {
        v1_real_features: v1,
        v2_real_features: v2,
        feature_increase_percent_x100: (v2 - v1) * 10_000 / v1,
    }
}

/// Returns all active relation rows for one accumulator perspective.
///
/// This calls the same donor geometry and row-index implementation used by
/// full-refresh and incremental NNUE evaluation.
#[cfg(feature = "anhoku")]
pub fn donor_receiver_pair_v2_active_rows(
    board: &Board,
    perspective: Color,
) -> Vec<DonorReceiverPairV2Row> {
    let mut rows = Vec::new();
    for &square in &Square::ALL {
        let Some(receiver) = board.colored_piece_on(square) else {
            continue;
        };
        let Some(donor_square) = single_donor_candidate_square(receiver.color, square) else {
            continue;
        };
        let Some(donor_piece) = single_donor_piece_on(board, receiver.color, donor_square) else {
            continue;
        };
        let oriented_square = orient_square(square, perspective);
        let relative_color = relative_color_index(perspective, receiver.color);
        let receiver_type = piece_slot(receiver.piece);
        let effective_type = piece_slot(donor_piece);
        rows.push(DonorReceiverPairV2Row {
            index: donor_receiver_pair_v2_index_components(
                oriented_square,
                relative_color,
                receiver_type,
                effective_type,
            ),
            oriented_square,
            relative_color,
            receiver_type,
            effective_type,
        });
    }
    rows
}

#[cfg(not(feature = "anhoku"))]
pub fn donor_receiver_pair_v2_active_rows(
    _board: &Board,
    _perspective: Color,
) -> Vec<DonorReceiverPairV2Row> {
    Vec::new()
}

impl NnuePositionState {
    fn perspective(&self, color: Color) -> &PerspectiveAccumulator {
        &self.perspectives[perspective_index(color)]
    }

    fn perspective_mut(&mut self, color: Color) -> &mut PerspectiveAccumulator {
        &mut self.perspectives[perspective_index(color)]
    }
}

fn read_feature_family(reader: &mut ByteReader<'_>) -> Result<FeatureFamily, NnueError> {
    let version = reader.read_u32()?;
    if version != VERSION {
        return Err(NnueError::new(format!(
            "unsupported NNUE version: expected 0x{VERSION:08x}, got 0x{version:08x}"
        )));
    }

    let hash = reader.read_u32()?;
    let family = FeatureFamily::from_network_hash(hash).ok_or_else(|| {
        NnueError::new(format!(
            "unexpected NNUE hash: expected one of 0x{HALFKAV2_NETWORK_HASH:08x}, \
0x{HALFKAV2_DONOR_SINGLE_NETWORK_HASH:08x}, \
0x{HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH:08x}, \
0x{HALFKAV2_DONOR_PAIR_NETWORK_HASH:08x}, \
0x{HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH:08x}, got 0x{hash:08x}"
        ))
    })?;
    Ok(family)
}

impl NnueModel {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NnueError> {
        if cfg!(feature = "extended-json") {
            return Err(NnueError::new(format!(
                "NNUE_UNSUPPORTED_RULESET: 9x9 models cannot be loaded by {}",
                haitaka::SelectedRule::NAME
            )));
        }
        let mut reader = ByteReader::new(bytes);
        // A small board loads only its own KingFreeA nets; every 9x9 family is rejected
        // before its header hash is even interpreted.
        let family = match read_feature_family(&mut reader) {
            Ok(FeatureFamily::KingFreeA) => FeatureFamily::KingFreeA,
            _ if !haitaka::SelectedRule::ALLOW_STANDARD_MODELS => {
                return Err(NnueError::new(format!(
                    "NNUE_UNSUPPORTED_RULESET: 9x9 models cannot be loaded by {}",
                    haitaka::SelectedRule::NAME
                )));
            }
            other => other?,
        };
        if !family_supported_by_build(family) {
            return Err(NnueError::new(format!(
                "NNUE family {:?} is not supported by this build configuration",
                family
            )));
        }

        let description_length = reader.read_u32()? as usize;
        let description = reader.read_string(description_length)?;

        reader.read_section_header(family.feature_transformer_hash())?;
        let transformer = FeatureTransformer::read(
            &mut reader,
            TRANSFORMED_FEATURE_DIMENSIONS,
            family.num_real_features(),
        )?;

        let buckets = BucketNetwork::read_stacks(&mut reader, TRANSFORMED_FEATURE_DIMENSIONS)?;

        reader.ensure_finished()?;

        Ok(Self {
            evaluation_multiplier: 1,
            description,
            family,
            transformer,
            buckets,
        })
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn feature_family_name(&self) -> &'static str {
        self.family.name()
    }

    /// Inspect the version and feature-family hash without loading network weights.
    /// The header must belong to a feature family recognized by this build.
    pub fn feature_family_from_header(bytes: &[u8]) -> Result<&'static str, NnueError> {
        Ok(read_feature_family(&mut ByteReader::new(bytes))?.name())
    }

    /// CPU diagnostic only; serialized weights and default evaluation are unchanged.
    pub fn with_evaluation_multiplier(mut self, multiplier: i32) -> Result<Self, String> {
        if !matches!(multiplier, 1 | 2) {
            return Err("evaluation multiplier must be 1 or 2".to_string());
        }
        self.evaluation_multiplier = multiplier;
        Ok(self)
    }

    fn scale_evaluation(&self, score: i32) -> i32 {
        if self.evaluation_multiplier == 1 {
            score
        } else {
            // Keep static scores outside the search mate band.
            score
                .saturating_mul(self.evaluation_multiplier)
                .clamp(-28_975, 28_975)
        }
    }

    pub fn evaluate(&self, board: &Board) -> i32 {
        self.evaluate_full_refresh(board)
    }

    pub fn build_position_state_full(&self, board: &Board) -> NnuePositionState {
        NnuePositionState {
            perspectives: [
                self.transformer
                    .build_perspective_accumulator(board, Color::Black, self.family),
                self.transformer
                    .build_perspective_accumulator(board, Color::White, self.family),
            ],
        }
    }

    pub fn evaluate_from_state(&self, board: &Board, state: &NnuePositionState) -> i32 {
        let bucket = bucket_for_board(board);
        let us = board.side_to_move();
        let them = !us;
        let our_accumulator = state.perspective(us);
        let their_accumulator = state.perspective(them);

        let mut transformed = [0u8; FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS];
        fill_transformed_features(
            &mut transformed[..TRANSFORMED_FEATURE_DIMENSIONS],
            &our_accumulator.sums,
        );
        fill_transformed_features(
            &mut transformed[TRANSFORMED_FEATURE_DIMENSIONS..],
            &their_accumulator.sums,
        );

        let bucket_network = &self.buckets[bucket];
        let output = bucket_network.evaluate(&transformed);
        let psqt = (our_accumulator.psqt[bucket] - their_accumulator.psqt[bucket]) / 2;

        self.scale_evaluation((psqt + output) / OUTPUT_SCALE)
    }

    pub fn evaluate_full_refresh(&self, board: &Board) -> i32 {
        let state = self.build_position_state_full(board);
        self.evaluate_from_state(board, &state)
    }

    /// Produce the exact production integer trace from an existing accumulator.
    #[doc(hidden)]
    pub fn r1_inference_trace_from_state(
        &self,
        board: &Board,
        state: &NnuePositionState,
    ) -> R1InferenceTrace {
        let bucket = bucket_for_board(board);
        let us = board.side_to_move();
        let them = !us;
        let our_accumulator = state.perspective(us);
        let their_accumulator = state.perspective(them);

        let mut transformed = [0u8; FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS];
        fill_transformed_features(
            &mut transformed[..TRANSFORMED_FEATURE_DIMENSIONS],
            &our_accumulator.sums,
        );
        fill_transformed_features(
            &mut transformed[TRANSFORMED_FEATURE_DIMENSIONS..],
            &their_accumulator.sums,
        );
        let bucket_network = &self.buckets[bucket];
        let mut hidden1 = [0i32; HIDDEN_LAYER_1_DIMENSIONS];
        bucket_network
            .hidden1
            .forward_into(&transformed, &mut hidden1);
        let hidden1_relu = clipped_relu_array(hidden1);
        let mut hidden2 = [0i32; HIDDEN_LAYER_2_DIMENSIONS];
        bucket_network
            .hidden2
            .forward_into(&hidden1_relu, &mut hidden2);
        let hidden2_relu = clipped_relu_array(hidden2);
        let output = bucket_network.output.forward_single(&hidden2_relu);
        let psqt = (our_accumulator.psqt[bucket] - their_accumulator.psqt[bucket]) / 2;
        let score = self.scale_evaluation((psqt + output) / OUTPUT_SCALE);

        R1InferenceTrace {
            black_accumulator: state.perspective(Color::Black).sums,
            white_accumulator: state.perspective(Color::White).sums,
            black_psqt: state.perspective(Color::Black).psqt,
            white_psqt: state.perspective(Color::White).psqt,
            transformed,
            hidden1,
            hidden1_relu,
            hidden2,
            hidden2_relu,
            output,
            psqt,
            score,
            bucket,
        }
    }

    /// Full-refresh form of [`NnueModel::r1_inference_trace_from_state`].
    #[doc(hidden)]
    pub fn r1_inference_trace_full_refresh(&self, board: &Board) -> R1InferenceTrace {
        let state = self.build_position_state_full(board);
        self.r1_inference_trace_from_state(board, &state)
    }

    #[doc(hidden)]
    pub fn force_affine_kernel(&mut self, kernel: AffineKernel) {
        for bucket in &mut self.buckets {
            bucket.hidden1.kernel = kernel;
            bucket.hidden2.kernel = kernel;
            bucket.output.kernel = kernel;
        }
    }

    pub fn apply_move(
        &self,
        parent_board: &Board,
        child_board: &Board,
        parent_state: &NnuePositionState,
        mv: Move,
    ) -> NnuePositionState {
        debug_assert_eq!(child_board.side_to_move(), !parent_board.side_to_move());

        let mut child_state = *parent_state;
        for &perspective in &[Color::Black, Color::White] {
            let new_king_square = child_board.king(perspective);
            let parent_accumulator = parent_state.perspective(perspective);

            if king_offset(self.family, new_king_square, perspective)
                != king_offset(self.family, parent_accumulator.king_square, perspective)
            {
                // The king move re-bases every base feature's king offset, so this
                // perspective is rebuilt from scratch (which also covers its donor
                // features via `active_features`).
                *child_state.perspective_mut(perspective) = self
                    .transformer
                    .build_perspective_accumulator(child_board, perspective, self.family);
            } else {
                // The base HalfKAv2 block updates exactly as before; donor blocks
                // (disjoint feature-index range) update via a separate local delta.
                let delta = build_feature_delta(
                    self.family,
                    parent_board,
                    child_board,
                    perspective,
                    parent_accumulator,
                    mv,
                );
                let perspective_accumulator = child_state.perspective_mut(perspective);
                self.transformer
                    .apply_delta(perspective_accumulator, &delta);
                self.transformer.apply_donor_delta(
                    perspective_accumulator,
                    parent_board,
                    child_board,
                    perspective,
                    self.family,
                    mv,
                );
                perspective_accumulator.king_square = new_king_square;
            }
        }

        // Correctness safety net for donor families: the incremental result must
        // be bit-identical to a full refresh. Debug builds only, so release NPS is
        // unaffected.
        #[cfg(debug_assertions)]
        if !matches!(self.family, FeatureFamily::HalfKAv2) {
            debug_assert_eq!(
                child_state,
                self.build_position_state_full(child_board),
                "incremental donor update diverged from full refresh"
            );
        }

        child_state
    }
}

/// Expands a quantized Anhoku DonorSingleEff network into the functionally
/// identical DonorReceiverPairV2 family. Each V1 donor row is copied into all
/// ten receiver-native slices; the base transformer, biases, PSQT values, and
/// bucket networks remain byte-for-byte unchanged.
#[cfg(feature = "anhoku")]
pub fn migrate_donor_single_to_receiver_pair_v2(bytes: &[u8]) -> Result<Vec<u8>, NnueError> {
    let mut reader = ByteReader::new(bytes);
    let version = reader.read_u32()?;
    if version != VERSION {
        return Err(NnueError::new(format!(
            "unsupported NNUE version for DonorReceiverPairV2 migration: expected 0x{VERSION:08x}, got 0x{version:08x}"
        )));
    }
    let network_hash = reader.read_u32()?;
    if network_hash != HALFKAV2_DONOR_SINGLE_NETWORK_HASH {
        return Err(NnueError::new(format!(
            "DonorReceiverPairV2 migration requires {DONOR_SINGLE_FEATURE_NAME} (hash 0x{HALFKAV2_DONOR_SINGLE_NETWORK_HASH:08x}); got hash 0x{network_hash:08x}"
        )));
    }
    let description_len = reader.read_u32()? as usize;
    reader.read_bytes(description_len)?;
    reader.read_section_header(feature_transformer_hash(
        HALFKAV2_DONOR_SINGLE_FEATURE_SET_HASH,
    ))?;

    let transformer_payload_start = reader.offset;
    let bias_bytes = TRANSFORMED_FEATURE_DIMENSIONS * 2;
    let v1_weight_bytes =
        (HALFKAV2_REAL_FEATURES + DONOR_SINGLE_REAL_FEATURES) * TRANSFORMED_FEATURE_DIMENSIONS * 2;
    let v1_psqt_bytes = (HALFKAV2_REAL_FEATURES + DONOR_SINGLE_REAL_FEATURES) * PSQT_BUCKETS * 4;
    reader.read_bytes(bias_bytes)?;
    reader.read_bytes(v1_weight_bytes)?;
    reader.read_bytes(v1_psqt_bytes)?;
    let tail_start = reader.offset;

    // Parse the complete source as a final structural and trailing-byte check.
    // This also guarantees that malformed bucket sections never produce a
    // seemingly valid migrated artifact.
    NnueModel::from_bytes(bytes)?;

    let v2_transformer_bytes = bias_bytes
        + (HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES)
            * TRANSFORMED_FEATURE_DIMENSIONS
            * 2
        + (HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES) * PSQT_BUCKETS * 4;
    let mut migrated = Vec::with_capacity(
        transformer_payload_start + v2_transformer_bytes + bytes.len() - tail_start,
    );
    migrated.extend_from_slice(&VERSION.to_le_bytes());
    migrated.extend_from_slice(&HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH.to_le_bytes());
    migrated.extend_from_slice(&(description_len as u32).to_le_bytes());
    migrated.extend_from_slice(&bytes[12..12 + description_len]);
    migrated.extend_from_slice(
        &feature_transformer_hash(HALFKAV2_DONOR_RECEIVER_PAIR_V2_FEATURE_SET_HASH).to_le_bytes(),
    );

    let bias_start = transformer_payload_start;
    let weight_start = bias_start + bias_bytes;
    let psqt_start = weight_start + v1_weight_bytes;
    migrated.extend_from_slice(&bytes[bias_start..weight_start]);
    append_v2_transformer_rows(
        &mut migrated,
        &bytes[weight_start..psqt_start],
        TRANSFORMED_FEATURE_DIMENSIONS * 2,
    );
    append_v2_transformer_rows(
        &mut migrated,
        &bytes[psqt_start..tail_start],
        PSQT_BUCKETS * 4,
    );
    migrated.extend_from_slice(&bytes[tail_start..]);
    Ok(migrated)
}

#[cfg(not(feature = "anhoku"))]
pub fn migrate_donor_single_to_receiver_pair_v2(_bytes: &[u8]) -> Result<Vec<u8>, NnueError> {
    Err(NnueError::new(
        "DonorReceiverPairV2 migration requires a haitaka_wasm build with feature `anhoku`",
    ))
}

/// Reads the production-quantized V2 relation rows without changing them.
#[cfg(feature = "anhoku")]
pub fn donor_receiver_pair_v2_quantized_rows(
    bytes: &[u8],
) -> Result<DonorReceiverPairV2QuantizedRows, NnueError> {
    let layout = donor_receiver_pair_v2_layout(bytes)?;
    let mut transformer =
        Vec::with_capacity(DONOR_RECEIVER_PAIR_V2_REAL_FEATURES * TRANSFORMED_FEATURE_DIMENSIONS);
    for chunk in bytes[layout.relation_weight_start..layout.relation_weight_end].chunks_exact(2) {
        transformer.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    let mut psqt = Vec::with_capacity(DONOR_RECEIVER_PAIR_V2_REAL_FEATURES * PSQT_BUCKETS);
    for chunk in bytes[layout.relation_psqt_start..layout.relation_psqt_end].chunks_exact(4) {
        psqt.push(i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(DonorReceiverPairV2QuantizedRows {
        transformer_dimensions: TRANSFORMED_FEATURE_DIMENSIONS,
        psqt_dimensions: PSQT_BUCKETS,
        transformer,
        psqt,
    })
}

#[cfg(not(feature = "anhoku"))]
pub fn donor_receiver_pair_v2_quantized_rows(
    _bytes: &[u8],
) -> Result<DonorReceiverPairV2QuantizedRows, NnueError> {
    Err(NnueError::new(
        "DonorReceiverPairV2 row access requires a haitaka_wasm build with feature `anhoku`",
    ))
}

/// Builds the audit-only collapsed V2 network. The supplied rows are indexed
/// by fixed (oriented square, relative color, effective type) group and copied
/// into all ten receiver-native slices. Every other byte is preserved.
#[cfg(feature = "anhoku")]
pub fn collapse_donor_receiver_pair_v2(
    bytes: &[u8],
    collapsed_transformer: &[i16],
    collapsed_psqt: &[i32],
) -> Result<Vec<u8>, NnueError> {
    const GROUPS: usize = SQUARES * Color::NUM * PIECE_TYPE_COUNT;
    if collapsed_transformer.len() != GROUPS * TRANSFORMED_FEATURE_DIMENSIONS {
        return Err(NnueError::new(format!(
            "collapsed transformer has {} values, expected {}",
            collapsed_transformer.len(),
            GROUPS * TRANSFORMED_FEATURE_DIMENSIONS
        )));
    }
    if collapsed_psqt.len() != GROUPS * PSQT_BUCKETS {
        return Err(NnueError::new(format!(
            "collapsed PSQT has {} values, expected {}",
            collapsed_psqt.len(),
            GROUPS * PSQT_BUCKETS
        )));
    }
    let layout = donor_receiver_pair_v2_layout(bytes)?;
    let mut collapsed = bytes.to_vec();
    for effective_type in 0..PIECE_TYPE_COUNT {
        for relative_color in 0..Color::NUM {
            for oriented_square in 0..SQUARES {
                let group = oriented_square
                    + relative_color * SQUARES
                    + effective_type * Color::NUM * SQUARES;
                for receiver_type in 0..PIECE_TYPE_COUNT {
                    let row = donor_receiver_pair_v2_index_components(
                        oriented_square,
                        relative_color,
                        receiver_type,
                        effective_type,
                    );
                    let weight_offset =
                        layout.relation_weight_start + row * TRANSFORMED_FEATURE_DIMENSIONS * 2;
                    for dimension in 0..TRANSFORMED_FEATURE_DIMENSIONS {
                        let value = collapsed_transformer
                            [group * TRANSFORMED_FEATURE_DIMENSIONS + dimension]
                            .to_le_bytes();
                        let offset = weight_offset + dimension * 2;
                        collapsed[offset..offset + 2].copy_from_slice(&value);
                    }
                    let psqt_offset = layout.relation_psqt_start + row * PSQT_BUCKETS * 4;
                    for dimension in 0..PSQT_BUCKETS {
                        let value = collapsed_psqt[group * PSQT_BUCKETS + dimension].to_le_bytes();
                        let offset = psqt_offset + dimension * 4;
                        collapsed[offset..offset + 4].copy_from_slice(&value);
                    }
                }
            }
        }
    }
    let model = NnueModel::from_bytes(&collapsed)?;
    if model.family != FeatureFamily::HalfKAv2DonorReceiverPairV2 {
        return Err(NnueError::new("collapsed network did not reload as V2"));
    }
    Ok(collapsed)
}

#[cfg(not(feature = "anhoku"))]
pub fn collapse_donor_receiver_pair_v2(
    _bytes: &[u8],
    _collapsed_transformer: &[i16],
    _collapsed_psqt: &[i32],
) -> Result<Vec<u8>, NnueError> {
    Err(NnueError::new(
        "DonorReceiverPairV2 collapse requires a haitaka_wasm build with feature `anhoku`",
    ))
}

#[cfg(feature = "anhoku")]
struct DonorReceiverPairV2Layout {
    relation_weight_start: usize,
    relation_weight_end: usize,
    relation_psqt_start: usize,
    relation_psqt_end: usize,
}

#[cfg(feature = "anhoku")]
fn donor_receiver_pair_v2_layout(bytes: &[u8]) -> Result<DonorReceiverPairV2Layout, NnueError> {
    let mut reader = ByteReader::new(bytes);
    let version = reader.read_u32()?;
    if version != VERSION {
        return Err(NnueError::new(format!(
            "unsupported NNUE version: expected 0x{VERSION:08x}, got 0x{version:08x}"
        )));
    }
    let hash = reader.read_u32()?;
    if hash != HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH {
        return Err(NnueError::new(format!(
            "V2 row access requires {DONOR_RECEIVER_PAIR_V2_FEATURE_NAME}; got network hash 0x{hash:08x}"
        )));
    }
    let description_len = reader.read_u32()? as usize;
    reader.read_bytes(description_len)?;
    reader.read_section_header(feature_transformer_hash(
        HALFKAV2_DONOR_RECEIVER_PAIR_V2_FEATURE_SET_HASH,
    ))?;
    reader.read_bytes(TRANSFORMED_FEATURE_DIMENSIONS * 2)?;
    let all_weight_start = reader.offset;
    let relation_weight_start =
        all_weight_start + HALFKAV2_REAL_FEATURES * TRANSFORMED_FEATURE_DIMENSIONS * 2;
    let relation_weight_end = relation_weight_start
        + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES * TRANSFORMED_FEATURE_DIMENSIONS * 2;
    reader.read_bytes(
        (HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES)
            * TRANSFORMED_FEATURE_DIMENSIONS
            * 2,
    )?;
    let all_psqt_start = reader.offset;
    let relation_psqt_start = all_psqt_start + HALFKAV2_REAL_FEATURES * PSQT_BUCKETS * 4;
    let relation_psqt_end =
        relation_psqt_start + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES * PSQT_BUCKETS * 4;
    reader.read_bytes(
        (HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES) * PSQT_BUCKETS * 4,
    )?;
    NnueModel::from_bytes(bytes)?;
    Ok(DonorReceiverPairV2Layout {
        relation_weight_start,
        relation_weight_end,
        relation_psqt_start,
        relation_psqt_end,
    })
}

#[cfg(feature = "anhoku")]
fn append_v2_transformer_rows(output: &mut Vec<u8>, v1_rows: &[u8], row_bytes: usize) {
    let base_bytes = HALFKAV2_REAL_FEATURES * row_bytes;
    output.extend_from_slice(&v1_rows[..base_bytes]);
    let donor_rows = &v1_rows[base_bytes..];
    for effective_type in 0..PIECE_TYPE_COUNT {
        for _receiver_type in 0..PIECE_TYPE_COUNT {
            for relative_color in 0..Color::NUM {
                for square in 0..SQUARES {
                    let v1_index = square
                        + effective_type * SQUARES
                        + relative_color * PIECE_TYPE_COUNT * SQUARES;
                    let start = v1_index * row_bytes;
                    output.extend_from_slice(&donor_rows[start..start + row_bytes]);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct FeatureTransformer {
    biases: Vec<i16>,
    weights: Vec<i16>,
    psqt_weights: Vec<i32>,
}

impl FeatureTransformer {
    fn read(reader: &mut ByteReader<'_>, width: usize, rows: usize) -> Result<Self, NnueError> {
        Ok(Self {
            biases: reader.read_i16_vec(width)?,
            weights: reader.read_i16_vec(width * rows)?,
            psqt_weights: reader.read_i32_vec(PSQT_BUCKETS * rows)?,
        })
    }

    fn build_perspective_accumulator(
        &self,
        board: &Board,
        perspective: Color,
        family: FeatureFamily,
    ) -> PerspectiveAccumulator {
        let king_square = board.king(perspective);
        let mut sums = [0i16; TRANSFORMED_FEATURE_DIMENSIONS];
        sums.copy_from_slice(&self.biases);
        let mut psqt = [0i32; PSQT_BUCKETS];
        let features = active_features(board, perspective, king_square, family);

        for &index in features.iter() {
            self.add_feature_to_arrays(&mut sums, &mut psqt, index);
        }

        PerspectiveAccumulator {
            king_square,
            sums,
            psqt,
        }
    }

    fn apply_delta(&self, accumulator: &mut PerspectiveAccumulator, delta: &FeatureDelta) {
        // One pass over the accumulator, a register-sized chunk at a time,
        // instead of one pass per feature. i16 wrapping arithmetic is the
        // same in any order, so the sums equal removing then adding.
        const CHUNK: usize = 32;
        const _: () = assert!(TRANSFORMED_FEATURE_DIMENSIONS % CHUNK == 0);
        let (removed, added) = (delta.removed(), delta.added());
        for start in (0..TRANSFORMED_FEATURE_DIMENSIONS).step_by(CHUNK) {
            let mut chunk: [i16; CHUNK] =
                accumulator.sums[start..start + CHUNK].try_into().unwrap();
            for &index in removed {
                let row = &self.weights[index * TRANSFORMED_FEATURE_DIMENSIONS + start..][..CHUNK];
                for (value, &weight) in chunk.iter_mut().zip(row) {
                    *value = value.wrapping_sub(weight);
                }
            }
            for &index in added {
                let row = &self.weights[index * TRANSFORMED_FEATURE_DIMENSIONS + start..][..CHUNK];
                for (value, &weight) in chunk.iter_mut().zip(row) {
                    *value = value.wrapping_add(weight);
                }
            }
            accumulator.sums[start..start + CHUNK].copy_from_slice(&chunk);
        }
        for &index in removed {
            let row = &self.psqt_weights[index * PSQT_BUCKETS..][..PSQT_BUCKETS];
            for (dst, &weight) in accumulator.psqt.iter_mut().zip(row) {
                *dst -= weight;
            }
        }
        for &index in added {
            let row = &self.psqt_weights[index * PSQT_BUCKETS..][..PSQT_BUCKETS];
            for (dst, &weight) in accumulator.psqt.iter_mut().zip(row) {
                *dst += weight;
            }
        }
    }

    /// Incrementally updates the donor feature block of one perspective.
    ///
    /// A move only changes board occupancy on a small set of squares, so only
    /// the donor features of those squares and of the squares they donate to can
    /// change. For each such influenced square we diff its donor features between
    /// the parent and child board and apply the difference.
    fn apply_donor_delta(
        &self,
        accumulator: &mut PerspectiveAccumulator,
        parent_board: &Board,
        child_board: &Board,
        perspective: Color,
        family: FeatureFamily,
        mv: Move,
    ) {
        // These families have no donor block (`for_each_donor_feature` adds nothing).
        if matches!(family, FeatureFamily::HalfKAv2 | FeatureFamily::KingFreeA) {
            return;
        }

        for square in affected_donor_squares(family, mv) {
            let mut parent_features = DonorFeatureBuffer::new();
            collect_donor_features(
                parent_board,
                perspective,
                family,
                square,
                &mut parent_features,
            );
            let mut child_features = DonorFeatureBuffer::new();
            collect_donor_features(
                child_board,
                perspective,
                family,
                square,
                &mut child_features,
            );

            for &index in parent_features.iter() {
                if !child_features.contains(index) {
                    self.remove_feature_from_arrays(
                        &mut accumulator.sums,
                        &mut accumulator.psqt,
                        index,
                    );
                }
            }
            for &index in child_features.iter() {
                if !parent_features.contains(index) {
                    self.add_feature_to_arrays(&mut accumulator.sums, &mut accumulator.psqt, index);
                }
            }
        }
    }

    fn add_feature_to_arrays(
        &self,
        sums: &mut [i16; TRANSFORMED_FEATURE_DIMENSIONS],
        psqt: &mut [i32; PSQT_BUCKETS],
        index: usize,
    ) {
        let weight_offset = index * TRANSFORMED_FEATURE_DIMENSIONS;
        for (sum, &weight) in sums
            .iter_mut()
            .zip(&self.weights[weight_offset..weight_offset + TRANSFORMED_FEATURE_DIMENSIONS])
        {
            *sum = add_i16(*sum, weight);
        }

        let psqt_offset = index * PSQT_BUCKETS;
        for (dst, &weight) in psqt
            .iter_mut()
            .zip(&self.psqt_weights[psqt_offset..psqt_offset + PSQT_BUCKETS])
        {
            *dst += weight;
        }
    }

    fn remove_feature_from_arrays(
        &self,
        sums: &mut [i16; TRANSFORMED_FEATURE_DIMENSIONS],
        psqt: &mut [i32; PSQT_BUCKETS],
        index: usize,
    ) {
        let weight_offset = index * TRANSFORMED_FEATURE_DIMENSIONS;
        for (sum, &weight) in sums
            .iter_mut()
            .zip(&self.weights[weight_offset..weight_offset + TRANSFORMED_FEATURE_DIMENSIONS])
        {
            *sum = sub_i16(*sum, weight);
        }

        let psqt_offset = index * PSQT_BUCKETS;
        for (dst, &weight) in psqt
            .iter_mut()
            .zip(&self.psqt_weights[psqt_offset..psqt_offset + PSQT_BUCKETS])
        {
            *dst -= weight;
        }
    }
}

#[derive(Debug, Clone)]
struct BucketNetwork {
    hidden1: AffineLayer,
    hidden2: AffineLayer,
    output: AffineLayer,
}

impl BucketNetwork {
    fn read_stacks(reader: &mut ByteReader<'_>, width: usize) -> Result<Vec<Self>, NnueError> {
        let mut buckets = Vec::with_capacity(LAYER_STACKS);
        for _ in 0..LAYER_STACKS {
            reader.read_section_header(output_layer_hash_for_transformer_width(width))?;
            buckets.push(Self::read(reader, width)?);
        }
        Ok(buckets)
    }

    fn evaluate(&self, transformed: &[u8]) -> i32 {
        let mut hidden1 = [0i32; HIDDEN_LAYER_1_DIMENSIONS];
        self.hidden1.forward_into(transformed, &mut hidden1);
        let hidden1_relu = clipped_relu_array(hidden1);
        let mut hidden2 = [0i32; HIDDEN_LAYER_2_DIMENSIONS];
        self.hidden2.forward_into(&hidden1_relu, &mut hidden2);
        let hidden2_relu = clipped_relu_array(hidden2);
        self.output.forward_single(&hidden2_relu)
    }

    fn read(reader: &mut ByteReader<'_>, width: usize) -> Result<Self, NnueError> {
        Ok(Self {
            hidden1: AffineLayer::read(reader, HIDDEN_LAYER_1_DIMENSIONS, 2 * width)?,
            hidden2: AffineLayer::read(
                reader,
                HIDDEN_LAYER_2_DIMENSIONS,
                PADDED_HIDDEN_LAYER_2_INPUT_DIMENSIONS,
            )?,
            output: AffineLayer::read(
                reader,
                OUTPUT_LAYER_DIMENSIONS,
                PADDED_OUTPUT_INPUT_DIMENSIONS,
            )?,
        })
    }
}

#[derive(Debug, Clone)]
struct AffineLayer {
    output_dimensions: usize,
    padded_input_dimensions: usize,
    biases: Vec<i32>,
    weights: Vec<i8>,
    kernel: AffineKernel,
}

impl AffineLayer {
    fn read(
        reader: &mut ByteReader<'_>,
        output_dimensions: usize,
        padded_input_dimensions: usize,
    ) -> Result<Self, NnueError> {
        Ok(Self {
            output_dimensions,
            padded_input_dimensions,
            biases: reader.read_i32_vec(output_dimensions)?,
            weights: reader.read_i8_vec(output_dimensions * padded_input_dimensions)?,
            kernel: AffineKernel::detected(),
        })
    }

    fn forward_into(&self, input: &[u8], output: &mut [i32]) {
        debug_assert_eq!(output.len(), self.output_dimensions);
        self.kernel.forward_into(
            input,
            &self.weights,
            &self.biases,
            self.padded_input_dimensions,
            output,
        );
    }

    fn forward_single(&self, input: &[u8]) -> i32 {
        debug_assert_eq!(self.output_dimensions, 1);
        self.kernel
            .forward_single(input, &self.weights, self.biases[0])
    }
}

#[derive(Debug, Clone, Copy)]
struct FeatureDelta {
    removed: [usize; MAX_DELTA_FEATURES],
    removed_len: usize,
    added: [usize; MAX_DELTA_FEATURES],
    added_len: usize,
}

impl FeatureDelta {
    fn push_removed(&mut self, index: usize) {
        debug_assert!(self.removed_len < MAX_DELTA_FEATURES);
        self.removed[self.removed_len] = index;
        self.removed_len += 1;
    }

    fn push_added(&mut self, index: usize) {
        debug_assert!(self.added_len < MAX_DELTA_FEATURES);
        self.added[self.added_len] = index;
        self.added_len += 1;
    }

    fn removed(&self) -> &[usize] {
        &self.removed[..self.removed_len]
    }

    fn added(&self) -> &[usize] {
        &self.added[..self.added_len]
    }
}

#[derive(Debug, Clone, Copy)]
struct ActiveFeatures {
    indices: [usize; MAX_ACTIVE_FEATURES],
    len: usize,
}

impl ActiveFeatures {
    fn push(&mut self, index: usize) {
        self.push_with_limit(index, MAX_ACTIVE_FEATURES);
    }

    fn push_with_limit(&mut self, index: usize, max_len: usize) {
        debug_assert!(max_len <= MAX_ACTIVE_FEATURES);
        debug_assert!(self.len < MAX_ACTIVE_FEATURES);
        debug_assert!(self.len < max_len);
        self.indices[self.len] = index;
        self.len += 1;
    }

    fn iter(&self) -> impl Iterator<Item = &usize> {
        self.indices[..self.len].iter()
    }
}

impl Default for ActiveFeatures {
    fn default() -> Self {
        Self {
            indices: [0; MAX_ACTIVE_FEATURES],
            len: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct ByteReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> ByteReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn read_section_header(&mut self, expected: u32) -> Result<(), NnueError> {
        let header = self.read_u32()?;
        if header != expected {
            return Err(NnueError::new(format!(
                "unexpected section hash: expected 0x{expected:08x}, got 0x{header:08x}"
            )));
        }
        Ok(())
    }

    fn read_string(&mut self, len: usize) -> Result<String, NnueError> {
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_u32(&mut self) -> Result<u32, NnueError> {
        let bytes = self.read_bytes(4)?;
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn read_i16_vec(&mut self, count: usize) -> Result<Vec<i16>, NnueError> {
        let bytes = self.read_bytes(count * 2)?;
        let mut values = Vec::with_capacity(count);
        for chunk in bytes.chunks_exact(2) {
            values.push(i16::from_le_bytes([chunk[0], chunk[1]]));
        }
        Ok(values)
    }

    fn read_i32_vec(&mut self, count: usize) -> Result<Vec<i32>, NnueError> {
        let bytes = self.read_bytes(count * 4)?;
        let mut values = Vec::with_capacity(count);
        for chunk in bytes.chunks_exact(4) {
            values.push(i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        Ok(values)
    }

    fn read_i8_vec(&mut self, count: usize) -> Result<Vec<i8>, NnueError> {
        let bytes = self.read_bytes(count)?;
        Ok(bytes.iter().map(|&byte| byte as i8).collect())
    }

    fn ensure_finished(&self) -> Result<(), NnueError> {
        if self.offset == self.bytes.len() {
            Ok(())
        } else {
            Err(NnueError::new(format!(
                "trailing bytes after NNUE payload: {}",
                self.bytes.len() - self.offset
            )))
        }
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], NnueError> {
        let end = self
            .offset
            .checked_add(len)
            .ok_or_else(|| NnueError::new("NNUE read overflow"))?;
        let bytes = self
            .bytes
            .get(self.offset..end)
            .ok_or_else(|| NnueError::new("unexpected end of NNUE file"))?;
        self.offset = end;
        Ok(bytes)
    }
}

#[derive(Debug, Clone)]
pub struct NnueError {
    message: String,
}

impl NnueError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for NnueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NnueError {}

fn add_i16(lhs: i16, rhs: i16) -> i16 {
    let value = i32::from(lhs) + i32::from(rhs);
    debug_assert!((i16::MIN as i32..=i16::MAX as i32).contains(&value));
    value as i16
}

fn sub_i16(lhs: i16, rhs: i16) -> i16 {
    let value = i32::from(lhs) - i32::from(rhs);
    debug_assert!((i16::MIN as i32..=i16::MAX as i32).contains(&value));
    value as i16
}

fn fill_transformed_features(output: &mut [u8], accumulator: &[i16]) {
    // The serializer scales FT weights/biases by 127, already in activation
    // units. Only affine hidden layers need the additional six-bit shift.
    clamp_accumulator(accumulator, output);
}

fn clipped_relu_array<const DIMENSIONS: usize>(input: [i32; DIMENSIONS]) -> [u8; DIMENSIONS] {
    clipped_relu::<WEIGHT_SCALE_BITS, DIMENSIONS>(&input)
}

fn bucket_for_board(board: &Board) -> usize {
    let piece_count = usize::try_from(board.occupied().len()).unwrap_or(0).max(1);
    (((piece_count - 1) * PSQT_BUCKETS) / MAX_PIECES).min(PSQT_BUCKETS - 1)
}

fn build_feature_delta(
    family: FeatureFamily,
    parent_board: &Board,
    child_board: &Board,
    perspective: Color,
    accumulator: &PerspectiveAccumulator,
    mv: Move,
) -> FeatureDelta {
    let mover = parent_board.side_to_move();
    let king_offset = king_offset(family, accumulator.king_square, perspective);
    let mut delta = FeatureDelta {
        removed: [0; MAX_DELTA_FEATURES],
        removed_len: 0,
        added: [0; MAX_DELTA_FEATURES],
        added_len: 0,
    };

    match mv {
        Move::Drop { piece, to } => {
            delta.push_added(board_feature_index(
                family,
                perspective,
                king_offset,
                mover,
                piece,
                to,
            ));
        }
        Move::BoardMove {
            from,
            to,
            promotion,
        } => {
            let moving_piece = parent_board
                .piece_on(from)
                .expect("moving piece should exist on source square");
            let final_piece = if promotion {
                moving_piece.promote()
            } else {
                moving_piece
            };

            delta.push_removed(board_feature_index(
                family,
                perspective,
                king_offset,
                mover,
                moving_piece,
                from,
            ));

            if let Some(captured_piece) = parent_board.piece_on(to) {
                delta.push_removed(board_feature_index(
                    family,
                    perspective,
                    king_offset,
                    parent_board.color_on(to).unwrap(),
                    captured_piece,
                    to,
                ));
            }

            delta.push_added(board_feature_index(
                family,
                perspective,
                king_offset,
                mover,
                final_piece,
                to,
            ));
        }
    }

    // Inventory may change for either color and for several species at once.
    // Diff the actual parent/child counts (sharing, cancellation, and fusion).
    for color in Color::ALL {
        for piece in HAND_PIECES {
            let before = hand_feature_count(parent_board, color, piece);
            let after = hand_feature_count(child_board, color, piece);
            for ordinal in after..before {
                delta.push_removed(hand_feature_index(
                    perspective,
                    king_offset,
                    color,
                    piece,
                    ordinal,
                ));
            }
            for ordinal in before..after {
                delta.push_added(hand_feature_index(
                    perspective,
                    king_offset,
                    color,
                    piece,
                    ordinal,
                ));
            }
        }
    }

    // A piece that leaves its square has moved, and a captured one is gone: the
    // block only ever loses rows.
    #[cfg(feature = "ningenshogi")]
    if family == FeatureFamily::KingFreeA {
        for square in parent_board.unmoved_pieces() & !child_board.unmoved_pieces() {
            let color = parent_board
                .color_on(square)
                .expect("unmoved piece should be on the board");
            delta.push_removed(unmoved_feature_index(perspective, color, square));
        }
    }
    delta
}

/// Copies of a hand piece that have a feature row. Hands grow without bound in
/// 増殖将棋: every copy from the 18th on shares one state.
fn hand_feature_count(board: &Board, color: Color, piece: Piece) -> usize {
    let count = board.num_in_hand(color, piece) as usize;
    if cfg!(feature = "zoshoku") {
        return count.min(POCKETS);
    }
    assert!(
        count <= POCKETS,
        "NNUE hand inventory exceeds feature capacity"
    );
    count
}

/// Row of an unmoved piece on `square` (own pieces first).
#[cfg(feature = "ningenshogi")]
fn unmoved_feature_index(perspective: Color, color: Color, square: Square) -> usize {
    let color_offset = if color == perspective { 0 } else { SQUARES };
    KING_FREE_BASE_FEATURES + color_offset + orient_square(square, perspective)
}

fn active_features(
    board: &Board,
    perspective: Color,
    king_square: Square,
    family: FeatureFamily,
) -> ActiveFeatures {
    let king_offset = king_offset(family, king_square, perspective);
    let mut features = ActiveFeatures::default();

    for &square in &Square::ALL {
        let Some(colored_piece) = board.colored_piece_on(square) else {
            continue;
        };

        features.push(board_feature_index(
            family,
            perspective,
            king_offset,
            colored_piece.color,
            colored_piece.piece,
            square,
        ));

        append_donor_features(
            &mut features,
            board,
            perspective,
            family,
            square,
            colored_piece.color,
        );
    }

    for &color in &[Color::Black, Color::White] {
        for &piece in &HAND_PIECES {
            for copy_index in 0..hand_feature_count(board, color, piece) {
                features.push(hand_feature_index(
                    perspective,
                    king_offset,
                    color,
                    piece,
                    copy_index,
                ));
            }
        }
    }

    #[cfg(feature = "ningenshogi")]
    if family == FeatureFamily::KingFreeA {
        for square in board.unmoved_pieces() {
            let color = board
                .color_on(square)
                .expect("unmoved piece should be on the board");
            features.push(unmoved_feature_index(perspective, color, square));
        }
    }

    features
}

fn append_donor_features(
    features: &mut ActiveFeatures,
    board: &Board,
    perspective: Color,
    family: FeatureFamily,
    square: Square,
    piece_color: Color,
) {
    let max = family.max_active_features();
    for_each_donor_feature(board, perspective, family, square, piece_color, |index| {
        features.push_with_limit(index, max);
    });
}

/// Enumerates the donor feature indices for the piece on `square`.
///
/// This is the single source of truth for donor-block geometry: both
/// full-refresh active-feature generation ([`append_donor_features`]) and the
/// incremental accumulator update ([`FeatureTransformer::apply_donor_delta`])
/// call it, so they cannot diverge in slot ordering or donor geometry.
fn for_each_donor_feature(
    board: &Board,
    perspective: Color,
    family: FeatureFamily,
    square: Square,
    piece_color: Color,
    mut emit: impl FnMut(usize),
) {
    match family {
        FeatureFamily::HalfKAv2 | FeatureFamily::KingFreeA => {}
        FeatureFamily::HalfKAv2DonorSingle
        | FeatureFamily::KingFreeADonorSingle
        | FeatureFamily::KingZone9ADonorSingle => {
            // The color plane is keyed on the donor's own color (matching the C++
            // training overlay's `donor_piece_index`), which differs from the
            // influenced piece's color for the enemy-donor variants: taimen/haimen
            // (an enemy donor) and the any-color neko variants (nekoneko/yokonekoneko),
            // whose run partner may be an enemy.
            #[cfg(any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko"
            ))]
            let donor = neko_partner_piece(board, piece_color, square);
            #[cfg(feature = "tenkyo")]
            let donor = board
                .colored_piece_on(square.flip())
                .map(|donor| (donor.color, donor.piece));
            #[cfg(not(any(
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo"
            )))]
            let donor = single_donor_candidate_square(piece_color, square)
                .and_then(|donor_square| single_donor_piece_on(board, piece_color, donor_square))
                .map(|donor_piece| (single_donor_color(piece_color), donor_piece));
            let Some((donor_color, donor_piece)) = donor else {
                return;
            };
            emit(
                family.base_features()
                    + donor_single_feature_index(perspective, donor_color, donor_piece, square),
            );
        }
        FeatureFamily::HalfKAv2DonorReceiverPairV2 => {
            // DonorReceiverPairV2 is intentionally Anhoku-only: the receiver's
            // native type is conjoined with the movement-donating piece type,
            // while the donor color plane and receiver-square orientation remain
            // identical to DonorSingleEff.
            #[cfg(feature = "anhoku")]
            let donor = single_donor_candidate_square(piece_color, square)
                .and_then(|donor_square| single_donor_piece_on(board, piece_color, donor_square))
                .map(|donor_piece| (piece_color, donor_piece));
            #[cfg(not(feature = "anhoku"))]
            let donor: Option<(Color, Piece)> = None;
            let Some((donor_color, donor_piece)) = donor else {
                return;
            };
            let Some(receiver_piece) = board.piece_on(square) else {
                return;
            };
            emit(
                HALFKAV2_REAL_FEATURES
                    + donor_receiver_pair_v2_feature_index(
                        perspective,
                        donor_color,
                        receiver_piece,
                        donor_piece,
                        square,
                    ),
            );
        }
        FeatureFamily::HalfKAv2DonorPair | FeatureFamily::KingFreeADonorPair => {
            for (slot, donor_square) in pair_donor_candidate_squares(square).into_iter().enumerate()
            {
                let Some(donor_square) = donor_square else {
                    continue;
                };
                let Some(donor_piece) = friendly_piece_on(board, piece_color, donor_square) else {
                    continue;
                };
                emit(
                    family.base_features()
                        + donor_pair_feature_index(
                            perspective,
                            piece_color,
                            slot,
                            donor_piece,
                            square,
                        ),
                );
            }
        }
        FeatureFamily::HalfKAv2DonorKnight8 | FeatureFamily::KingFreeADonorKnight8 => {
            for (slot, donor_square) in knight8_donor_candidate_squares(piece_color, square)
                .into_iter()
                .enumerate()
            {
                let Some(donor_square) = donor_square else {
                    continue;
                };
                let Some(donor_piece) = friendly_piece_on(board, piece_color, donor_square) else {
                    continue;
                };
                emit(
                    family.base_features()
                        + donor_knight8_feature_index(
                            perspective,
                            piece_color,
                            slot,
                            donor_piece,
                            square,
                        ),
                );
            }
        }
    }
}

/// Small fixed-capacity buffer for the donor features of a single square.
///
/// A square contributes at most one donor feature per slot, so the knight-8
/// slot count is an upper bound across all families.
struct DonorFeatureBuffer {
    indices: [usize; DONOR_KNIGHT8_SLOT_COUNT],
    len: usize,
}

impl DonorFeatureBuffer {
    fn new() -> Self {
        Self {
            indices: [0; DONOR_KNIGHT8_SLOT_COUNT],
            len: 0,
        }
    }

    fn push(&mut self, index: usize) {
        debug_assert!(self.len < DONOR_KNIGHT8_SLOT_COUNT);
        self.indices[self.len] = index;
        self.len += 1;
    }

    fn iter(&self) -> impl Iterator<Item = &usize> {
        self.indices[..self.len].iter()
    }

    fn contains(&self, index: usize) -> bool {
        self.indices[..self.len].contains(&index)
    }
}

/// Collects the donor features of the piece on `square` (if any) into `buffer`.
fn collect_donor_features(
    board: &Board,
    perspective: Color,
    family: FeatureFamily,
    square: Square,
    buffer: &mut DonorFeatureBuffer,
) {
    let Some(colored_piece) = board.colored_piece_on(square) else {
        return;
    };
    for_each_donor_feature(
        board,
        perspective,
        family,
        square,
        colored_piece.color,
        |index| buffer.push(index),
    );
}

/// Returns the set of influenced squares whose donor features can change as a
/// result of `mv` (neko run-reflection variants).
///
/// A neko move only changes board occupancy on its `from`/`to` squares, but each
/// such change re-segments the entire run *line* it sits on (a file for
/// `neko`/`nekoneko`, a rank for `yokoneko`/`yokonekoneko`), so any piece on those
/// lines can acquire a new run partner. Returning the whole touched line(s) is a
/// complete superset: a square off both lines keeps its segmentation and diffs to
/// zero. Returned as a `BitBoard` so the two lines are de-duplicated.
#[cfg(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko"
))]
fn affected_donor_squares(_family: FeatureFamily, mv: Move) -> BitBoard {
    let line_of = |sq: Square| -> BitBoard {
        #[cfg(any(feature = "yokoneko", feature = "yokonekoneko"))]
        {
            sq.rank().bitboard()
        }
        #[cfg(not(any(feature = "yokoneko", feature = "yokonekoneko")))]
        {
            sq.file().bitboard()
        }
    };
    match mv {
        Move::Drop { to, .. } => line_of(to),
        Move::BoardMove { from, to, .. } => line_of(from) | line_of(to),
    }
}

#[cfg(feature = "tenkyo")]
fn affected_donor_squares(_family: FeatureFamily, mv: Move) -> BitBoard {
    let mut squares = BitBoard::EMPTY;
    let mut add = |square: Square| {
        squares |= square.bitboard();
        squares |= square.flip().bitboard();
    };
    match mv {
        Move::Drop { to, .. } => add(to),
        Move::BoardMove { from, to, .. } => {
            add(from);
            add(to);
        }
    }
    squares
}

/// Returns the set of influenced squares whose donor features can change as a
/// result of `mv`.
///
/// This is the move's changed squares plus, for each changed square, the
/// squares that read it as a donor candidate (its "neighbourhood"). Returned as
/// a `BitBoard` so overlapping neighbourhoods are de-duplicated; double-applying
/// a square's diff would corrupt the accumulator.
#[cfg(not(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo"
)))]
fn affected_donor_squares(family: FeatureFamily, mv: Move) -> BitBoard {
    let mut squares = BitBoard::EMPTY;
    let add_with_neighborhood = |square: Square, squares: &mut BitBoard| {
        *squares |= square.bitboard();
        for neighbor in donor_influence_neighborhood(family, square)
            .into_iter()
            .flatten()
        {
            *squares |= neighbor.bitboard();
        }
    };

    match mv {
        Move::Drop { to, .. } => add_with_neighborhood(to, &mut squares),
        Move::BoardMove { from, to, .. } => {
            add_with_neighborhood(from, &mut squares);
            add_with_neighborhood(to, &mut squares);
        }
    }

    squares
}

/// Returns the squares that read `square` as one of their donor candidates.
///
/// Each family's donor-candidate offset set is symmetric under negation (the
/// vertical pair for single-donor, the horizontal pair for pair-donor, and the
/// negation-symmetric 8 knight offsets), so the candidate geometry is its own
/// inverse and is colour-independent as a set. (The neko variants use a whole-line
/// affected set instead; see their `affected_donor_squares`.)
#[cfg(not(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo"
)))]
fn donor_influence_neighborhood(
    family: FeatureFamily,
    square: Square,
) -> [Option<Square>; DONOR_KNIGHT8_SLOT_COUNT] {
    let mut neighbors = [None; DONOR_KNIGHT8_SLOT_COUNT];
    match family {
        FeatureFamily::HalfKAv2 | FeatureFamily::KingFreeA => {}
        FeatureFamily::HalfKAv2DonorSingle
        | FeatureFamily::HalfKAv2DonorReceiverPairV2
        | FeatureFamily::KingFreeADonorSingle
        | FeatureFamily::KingZone9ADonorSingle => {
            neighbors[0] = square.try_offset(0, 1);
            neighbors[1] = square.try_offset(0, -1);
        }
        FeatureFamily::HalfKAv2DonorPair | FeatureFamily::KingFreeADonorPair => {
            neighbors[0] = square.try_offset(1, 0);
            neighbors[1] = square.try_offset(-1, 0);
        }
        FeatureFamily::HalfKAv2DonorKnight8 | FeatureFamily::KingFreeADonorKnight8 => {
            neighbors = knight8_donor_candidate_squares(Color::Black, square);
        }
    }
    neighbors
}

fn king_offset(family: FeatureFamily, king_square: Square, perspective: Color) -> usize {
    match family {
        FeatureFamily::KingFreeADonorSingle
        | FeatureFamily::KingFreeADonorPair
        | FeatureFamily::KingFreeADonorKnight8
        | FeatureFamily::KingFreeA => 0,
        FeatureFamily::KingZone9ADonorSingle => {
            king_zone(orient_square(king_square, perspective)) * KING_FREE_BASE_FEATURES
        }
        _ => orient_square(king_square, perspective) * PIECE_INDICES,
    }
}

/// Zone of an oriented own-king square (rank 0 = the perspective's back rank).
const fn king_zone(oriented_square: usize) -> usize {
    let file_group = (oriented_square % 9) / 3;
    let rank = oriented_square / 9;
    let rank_group = if rank == 0 {
        0
    } else if rank == 1 {
        1
    } else {
        2
    };
    rank_group * 3 + file_group
}

fn board_feature_index(
    family: FeatureFamily,
    perspective: Color,
    king_offset: usize,
    color: Color,
    piece: Piece,
    square: Square,
) -> usize {
    if family.has_king_free_block() && piece == Piece::King && color != perspective {
        return king_offset + KING_FREE_ENEMY_KING_OFFSET + orient_square(square, perspective);
    }
    king_offset + piece_square_index(perspective, color, piece) + orient_square(square, perspective)
}

fn hand_feature_index(
    perspective: Color,
    king_offset: usize,
    color: Color,
    piece: Piece,
    copy_index: usize,
) -> usize {
    king_offset + piece_hand_index(perspective, color, piece) + copy_index
}

// `color` is the donor's own color (not the influenced piece's), so the color
// plane matches `donor_piece_index` in the C++ training overlay. They coincide for
// friendly donors and differ for enemy donors (taimen/haimen).
fn donor_single_feature_index(
    perspective: Color,
    color: Color,
    donor_piece: Piece,
    square: Square,
) -> usize {
    orient_square(square, perspective)
        + piece_slot(donor_piece) * SQUARES
        + relative_color_index(perspective, color) * PIECE_TYPE_COUNT * SQUARES
}

fn donor_receiver_pair_v2_feature_index(
    perspective: Color,
    donor_color: Color,
    receiver_piece: Piece,
    donor_piece: Piece,
    square: Square,
) -> usize {
    donor_receiver_pair_v2_index_components(
        orient_square(square, perspective),
        relative_color_index(perspective, donor_color),
        piece_slot(receiver_piece),
        piece_slot(donor_piece),
    )
}

const fn donor_receiver_pair_v2_index_components(
    oriented_square: usize,
    relative_color: usize,
    receiver_type: usize,
    effective_type: usize,
) -> usize {
    oriented_square
        + relative_color * SQUARES
        + receiver_type * Color::NUM * SQUARES
        + effective_type * PIECE_TYPE_COUNT * Color::NUM * SQUARES
}

fn donor_pair_feature_index(
    perspective: Color,
    color: Color,
    slot: usize,
    donor_piece: Piece,
    square: Square,
) -> usize {
    orient_square(square, perspective)
        + piece_slot(donor_piece) * SQUARES
        + (relative_color_index(perspective, color) + slot * Color::NUM)
            * PIECE_TYPE_COUNT
            * SQUARES
}

fn donor_knight8_feature_index(
    perspective: Color,
    color: Color,
    slot: usize,
    donor_piece: Piece,
    square: Square,
) -> usize {
    orient_square(square, perspective)
        + piece_slot(donor_piece) * SQUARES
        + (relative_color_index(perspective, color) + slot * Color::NUM)
            * PIECE_TYPE_COUNT
            * SQUARES
}

fn orient_square(square: Square, perspective: Color) -> usize {
    let compact = variant_square(square);
    if perspective == Color::Black {
        compact
    } else {
        let file = compact % FILES;
        let rank = compact / FILES;
        file + (RANKS - 1 - rank) * FILES
    }
}

fn variant_square(square: Square) -> usize {
    let file = FILES - 1 - square.file() as usize;
    let rank = RANKS - 1 - square.rank() as usize;
    file + rank * FILES
}

fn piece_square_index(perspective: Color, color: Color, piece: Piece) -> usize {
    let slot = piece_slot(piece);
    let color_offset = if piece == Piece::King {
        0
    } else if color == perspective {
        0
    } else {
        1
    };

    (2 * slot + color_offset) * SQUARES
}

fn piece_hand_index(perspective: Color, color: Color, piece: Piece) -> usize {
    let slot = piece_slot(piece.unpromote());
    debug_assert!(slot < PIECE_TYPE_COUNT - 1);
    let color_offset = relative_color_index(perspective, color);
    NON_DROP_PIECE_INDICES + (2 * slot + color_offset) * POCKETS
}

fn relative_color_index(perspective: Color, color: Color) -> usize {
    if color == perspective { 0 } else { 1 }
}

fn perspective_index(color: Color) -> usize {
    match color {
        Color::Black => 0,
        Color::White => 1,
    }
}

fn piece_slot(piece: Piece) -> usize {
    match piece {
        Piece::Bishop => 0,
        Piece::Rook => 1,
        Piece::Silver => 2,
        Piece::PRook => 3,
        Piece::Pawn => 4,
        Piece::Lance => 5,
        Piece::Knight => 6,
        Piece::Gold | Piece::Tokin | Piece::PLance | Piece::PKnight | Piece::PSilver => 7,
        Piece::PBishop => 8,
        Piece::King => 9,
    }
}

fn friendly_piece_on(board: &Board, color: Color, square: Square) -> Option<Piece> {
    let colored_piece = board.colored_piece_on(square)?;
    (colored_piece.color == color).then_some(colored_piece.piece)
}

/// Returns the run-reflection partner's color and piece for the neko variants.
///
/// Mirrors `haitaka::variant_rules::neko::run_partner_square`: each line (file for
/// `neko`/`nekoneko`, rank for `yokoneko`/`yokonekoneko`) is segmented into maximal
/// runs (broken by empty squares, and by a color change for the friendly-only
/// variants) and the `i`-th piece from each end swap abilities. The effective
/// (donor) piece for the influenced square is its partner's piece type, and the
/// donor color plane is keyed on the partner's own color (the enemy for an
/// any-color cross-color pairing in nekoneko/yokonekoneko).
#[cfg(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko"
))]
fn neko_partner_piece(board: &Board, color: Color, square: Square) -> Option<(Color, Piece)> {
    const HORIZONTAL: bool = cfg!(any(feature = "yokoneko", feature = "yokonekoneko"));
    const ANY_COLOR: bool = cfg!(any(feature = "nekoneko", feature = "yokonekoneko"));

    let line_square = |line: usize, pos: usize| -> Square {
        if HORIZONTAL {
            Square::new(File::index_const(pos), Rank::index_const(line))
        } else {
            Square::new(File::index_const(line), Rank::index_const(pos))
        }
    };
    let in_run = |line: usize, pos: usize| -> bool {
        let sq = line_square(line, pos);
        if ANY_COLOR {
            board.piece_on(sq).is_some()
        } else {
            board.color_on(sq) == Some(color)
        }
    };

    let (line, pos) = if HORIZONTAL {
        (square.rank() as usize, square.file() as usize)
    } else {
        (square.file() as usize, square.rank() as usize)
    };

    if !in_run(line, pos) {
        return None;
    }
    let mut lo = pos;
    while lo > 0 && in_run(line, lo - 1) {
        lo -= 1;
    }
    let mut hi = pos;
    while hi + 1 < 9 && in_run(line, hi + 1) {
        hi += 1;
    }
    let partner = lo + hi - pos;
    if partner == pos {
        return None;
    }
    let colored = board.colored_piece_on(line_square(line, partner))?;
    Some((colored.color, colored.piece))
}

/// Returns the donor piece on `square` for the single-donor families.
///
/// Same-side variants (annan/anhoku) read a friendly donor; face-off variants
/// (taimen/haimen) read an enemy donor. `color` is always the influenced piece's
/// own color.
#[cfg(not(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo"
)))]
fn single_donor_piece_on(board: &Board, color: Color, square: Square) -> Option<Piece> {
    friendly_piece_on(board, single_donor_color(color), square)
}

/// Color of the donor for the single-donor families, given the influenced piece's
/// color: friendly for annan/anhoku, the enemy for taimen/haimen. The donor block's
/// color plane is keyed on this color, matching the C++ training overlay. (The neko
/// variants read the partner's color directly from the board instead.)
#[cfg(not(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo"
)))]
fn single_donor_color(piece_color: Color) -> Color {
    #[cfg(any(feature = "taimen", feature = "haimen"))]
    {
        !piece_color
    }
    #[cfg(not(any(feature = "taimen", feature = "haimen")))]
    {
        piece_color
    }
}

#[cfg(not(any(
    feature = "neko",
    feature = "nekoneko",
    feature = "yokoneko",
    feature = "yokonekoneko",
    feature = "tenkyo"
)))]
fn single_donor_candidate_square(color: Color, square: Square) -> Option<Square> {
    // annan (friendly behind) and haimen (enemy behind) look at the square behind.
    #[cfg(any(feature = "annan", feature = "haimen", feature = "tenjiku"))]
    {
        return match color {
            Color::Black => square.try_offset(0, 1),
            Color::White => square.try_offset(0, -1),
        };
    }

    // anhoku (friendly in front) and taimen (enemy in front) look at the square in front.
    #[cfg(any(feature = "anhoku", feature = "taimen"))]
    {
        return match color {
            Color::Black => square.try_offset(0, -1),
            Color::White => square.try_offset(0, 1),
        };
    }

    #[cfg(not(any(
        feature = "annan",
        feature = "anhoku",
        feature = "taimen",
        feature = "haimen",
        feature = "tenjiku"
    )))]
    {
        let _ = (color, square);
        None
    }
}

fn pair_donor_candidate_squares(square: Square) -> [Option<Square>; DONOR_PAIR_SLOT_COUNT] {
    [square.try_offset(1, 0), square.try_offset(-1, 0)]
}

fn knight8_donor_candidate_squares(
    color: Color,
    square: Square,
) -> [Option<Square>; DONOR_KNIGHT8_SLOT_COUNT] {
    [
        square_from_relative_offsets(color, square, 1, 2),
        square_from_relative_offsets(color, square, -1, 2),
        square_from_relative_offsets(color, square, -2, 1),
        square_from_relative_offsets(color, square, -2, -1),
        square_from_relative_offsets(color, square, -1, -2),
        square_from_relative_offsets(color, square, 1, -2),
        square_from_relative_offsets(color, square, 2, -1),
        square_from_relative_offsets(color, square, 2, 1),
    ]
}

fn square_from_relative_offsets(
    color: Color,
    square: Square,
    left_offset: i8,
    forward_offset: i8,
) -> Option<Square> {
    let file_offset = match color {
        Color::Black => left_offset,
        Color::White => -left_offset,
    };
    let rank_offset = match color {
        Color::Black => -forward_offset,
        Color::White => forward_offset,
    };
    square.try_offset(file_offset, rank_offset)
}

const fn family_supported_by_build(family: FeatureFamily) -> bool {
    match family {
        FeatureFamily::HalfKAv2 => true,
        FeatureFamily::HalfKAv2DonorSingle => cfg!(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        )),
        FeatureFamily::HalfKAv2DonorReceiverPairV2 => cfg!(feature = "anhoku"),
        FeatureFamily::HalfKAv2DonorPair => cfg!(feature = "antouzai"),
        FeatureFamily::HalfKAv2DonorKnight8 => cfg!(feature = "anki"),
        FeatureFamily::KingFreeADonorSingle => cfg!(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        )),
        FeatureFamily::KingZone9ADonorSingle => cfg!(feature = "anhoku"),
        FeatureFamily::KingFreeADonorPair => cfg!(feature = "antouzai"),
        FeatureFamily::KingFreeADonorKnight8 => cfg!(feature = "anki"),
        FeatureFamily::KingFreeA => {
            cfg!(all(
                feature = "plain-king-free",
                not(feature = "donor-category")
            ))
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[cfg(not(any(feature = "variant-board", feature = "extended-json")))]
mod tests {
    use super::*;
    use rand::prelude::IndexedRandom;
    use rand::{Rng, SeedableRng, rng, rngs::StdRng};
    use std::path::PathBuf;

    #[test]
    fn transformer_activation_preserves_serializer_scale() {
        // serialize.py stores round(float_activation * 127).
        for (encoded, expected) in [
            (-128, 0),
            (0, 0),
            (1, 1),
            (63, 63),
            (64, 64),
            (126, 126),
            (127, 127),
            (128, 127),
        ] {
            let mut output = [0; 1];
            fill_transformed_features(&mut output, &[encoded]);
            assert_eq!(output, [expected]);
        }
        // Hidden affine products, unlike FT accumulators, carry weight scale 64.
        assert_eq!(
            clipped_relu_array([63, 64, 127 * 64, 128 * 64]),
            [0, 1, 127, 127]
        );
    }

    #[test]
    #[ignore = "requires HAITAKA_NNUE_TEST_MODEL"]
    fn diagnostic_multiplier_matches_full_incremental_and_trace() {
        let model = load_phase6_test_nnue().expect("explicit NNUE fixture must load");
        let doubled = model.clone().with_evaluation_multiplier(2).unwrap();
        assert!(model.clone().with_evaluation_multiplier(0).is_err());
        assert!(model.clone().with_evaluation_multiplier(3).is_err());
        assert_eq!(model.scale_evaluation(i32::MAX), i32::MAX);
        assert_eq!(doubled.scale_evaluation(i32::MAX), 28_975);
        assert_eq!(doubled.scale_evaluation(i32::MIN), -28_975);
        let mut board = Board::startpos();
        let mut rng = StdRng::seed_from_u64(20260908);
        for _ in 0..32 {
            let state = model.build_position_state_full(&board);
            let expected = model
                .evaluate_full_refresh(&board)
                .saturating_mul(2)
                .clamp(-28_975, 28_975);
            assert_eq!(doubled.evaluate_from_state(&board, &state), expected);
            assert_eq!(doubled.evaluate_full_refresh(&board), expected);
            assert_eq!(
                doubled.r1_inference_trace_from_state(&board, &state).score,
                expected
            );
            let moves = collect_legal_moves(&board);
            let Some(mv) = moves.choose(&mut rng) else {
                break;
            };
            board.play_unchecked(*mv);
        }
    }

    fn load_test_nnue() -> Option<NnueModel> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shogi-878ca61334a7.nnue");
        let bytes = std::fs::read(path).ok()?;
        NnueModel::from_bytes(&bytes).ok()
    }

    fn load_phase6_test_nnue() -> Option<NnueModel> {
        let path = std::env::var_os("HAITAKA_NNUE_TEST_MODEL")?;
        let bytes = std::fs::read(path).ok()?;
        NnueModel::from_bytes(&bytes).ok()
    }

    fn assert_affine_layer_matches_scalar(
        layer: &AffineLayer,
        input_dimensions: usize,
        rng: &mut StdRng,
    ) {
        let input: Vec<u8> = (0..input_dimensions)
            .map(|_| rng.random_range(0..=127))
            .collect();
        let mut scalar = vec![0; layer.output_dimensions];
        let mut optimized = vec![0; layer.output_dimensions];
        AffineKernel::scalar().forward_into(
            &input,
            &layer.weights,
            &layer.biases,
            layer.padded_input_dimensions,
            &mut scalar,
        );
        layer.kernel.forward_into(
            &input,
            &layer.weights,
            &layer.biases,
            layer.padded_input_dimensions,
            &mut optimized,
        );
        assert_eq!(optimized, scalar, "{} kernel", layer.kernel.name());
    }

    #[test]
    fn real_donor_model_affine_layers_and_evaluation_match_scalar() {
        let Some(model) = load_phase6_test_nnue() else {
            return;
        };
        assert_eq!(model.family, FeatureFamily::HalfKAv2DonorSingle);
        assert_ne!(AffineKernel::detected(), AffineKernel::scalar());

        let mut rng = StdRng::seed_from_u64(0x600d_affe);
        for bucket in &model.buckets {
            assert_affine_layer_matches_scalar(
                &bucket.hidden1,
                FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS,
                &mut rng,
            );
            assert_affine_layer_matches_scalar(
                &bucket.hidden2,
                HIDDEN_LAYER_1_DIMENSIONS,
                &mut rng,
            );
            assert_affine_layer_matches_scalar(&bucket.output, HIDDEN_LAYER_2_DIMENSIONS, &mut rng);
        }

        let mut scalar_model = model.clone();
        scalar_model.force_affine_kernel(AffineKernel::scalar());
        for sfen in [haitaka::SFEN_STARTPOS, haitaka::SFEN_6PIECE_HANDICAP] {
            let board = Board::from_sfen(sfen).unwrap();
            let state = model.build_position_state_full(&board);
            assert_eq!(
                model.evaluate_from_state(&board, &state),
                scalar_model.evaluate_from_state(&board, &state),
            );
        }

        let optimized_search = crate::search_impl_with_eval_mode(
            haitaka::SFEN_STARTPOS,
            3,
            std::sync::Arc::new(model),
            crate::SearchEvalMode::Incremental,
        )
        .unwrap();
        let scalar_search = crate::search_impl_with_eval_mode(
            haitaka::SFEN_STARTPOS,
            3,
            std::sync::Arc::new(scalar_model),
            crate::SearchEvalMode::Incremental,
        )
        .unwrap();
        assert_eq!(optimized_search.best_move, scalar_search.best_move);
        assert_eq!(optimized_search.best_score, scalar_search.best_score);
    }

    #[test]
    fn phase6_100ms_nps_diagnostic() {
        let Some(model) = load_phase6_test_nnue() else {
            return;
        };
        let mut scalar_model = model.clone();
        scalar_model.force_affine_kernel(AffineKernel::scalar());
        let model = std::sync::Arc::new(model);
        let scalar_model = std::sync::Arc::new(scalar_model);

        let mut optimized_nps = Vec::new();
        let mut scalar_nps = Vec::new();
        for _ in 0..3 {
            let scalar = crate::search_iterative_deepening_impl_with_eval_mode_and_dfpn_mode(
                haitaka::SFEN_STARTPOS,
                64,
                100,
                scalar_model.clone(),
                crate::SearchEvalMode::Incremental,
                false,
            )
            .unwrap();
            let optimized = crate::search_iterative_deepening_impl_with_eval_mode_and_dfpn_mode(
                haitaka::SFEN_STARTPOS,
                64,
                100,
                model.clone(),
                crate::SearchEvalMode::Incremental,
                false,
            )
            .unwrap();
            scalar_nps.push(scalar.nps);
            optimized_nps.push(optimized.nps);
        }
        scalar_nps.sort_by(f64::total_cmp);
        optimized_nps.sort_by(f64::total_cmp);
        let scalar_median = scalar_nps[1];
        let optimized_median = optimized_nps[1];
        let speedup = optimized_median / scalar_median;
        eprintln!(
            "phase6 100ms diagnostic: scalar={scalar_median:.0} NPS, optimized={optimized_median:.0} NPS, speedup={speedup:.2}x"
        );
        assert!(
            speedup >= 1.5,
            "optimized NNUE NPS speedup {speedup:.2}x is below the Phase 6 gate"
        );
    }

    fn collect_legal_moves(board: &Board) -> Vec<Move> {
        let mut moves = Vec::new();
        board.generate_moves(|piece_moves| {
            moves.extend(piece_moves);
            false
        });
        moves
    }

    fn assert_single_move_matches_full(sfen: &str, mv: &str) {
        let Some(model) = load_test_nnue() else {
            return;
        };

        let board = Board::from_sfen(sfen).unwrap();
        let mv: Move = mv.parse().unwrap();
        assert!(board.is_legal(mv), "move {mv} should be legal for {sfen}");

        let parent_state = model.build_position_state_full(&board);
        let mut child = board.clone();
        child.play_unchecked(mv);

        let incremental = model.apply_move(&board, &child, &parent_state, mv);
        let full_refresh = model.build_position_state_full(&child);

        assert_eq!(incremental, full_refresh);
        assert_eq!(
            model.evaluate_from_state(&child, &incremental),
            model.evaluate_from_state(&child, &full_refresh)
        );
        assert_eq!(
            model.evaluate_from_state(&child, &incremental),
            model.evaluate_full_refresh(&child)
        );
    }

    fn deterministic_rollout_matches_full(mut board: Board, plies: usize) {
        let Some(model) = load_test_nnue() else {
            return;
        };

        let mut state = model.build_position_state_full(&board);
        for _ in 0..plies {
            let mut moves = collect_legal_moves(&board);
            if moves.is_empty() {
                break;
            }
            moves.sort_unstable_by_key(|mv| mv.to_string());
            let mv = moves[0];
            let mut child = board.clone();
            child.play_unchecked(mv);

            let incremental = model.apply_move(&board, &child, &state, mv);
            let full_refresh = model.build_position_state_full(&child);
            assert_eq!(incremental, full_refresh);
            assert_eq!(
                model.evaluate_from_state(&child, &incremental),
                model.evaluate_full_refresh(&child)
            );

            board = child;
            state = incremental;
        }
    }

    #[test]
    fn computes_expected_piece_constants() {
        let profile_hash_delta = if cfg!(feature = "nnue-l1-256") {
            0x0000_00c0
        } else {
            0
        };

        assert_eq!(
            NNUE_TRANSFORMER_WIDTH,
            if cfg!(feature = "nnue-l1-256") {
                256
            } else {
                512
            }
        );
        assert_eq!(NNUE_TRANSFORMER_OUTPUT_WIDTH, NNUE_TRANSFORMER_WIDTH * 2);
        assert_eq!(
            NNUE_OUTPUT_LAYER_HASH,
            if cfg!(feature = "nnue-l1-256") {
                0x6333_700a
            } else {
                0x6333_76ca
            }
        );
        assert_eq!(PIECE_INDICES, 1_863);
        assert_eq!(HALFKAV2_REAL_FEATURES, 150_903);
        assert_eq!(HALFKAV2_NETWORK_HASH, 0x3c103e72 ^ profile_hash_delta);
        #[cfg(feature = "annan")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x1810b26d ^ profile_hash_delta
        );
        #[cfg(feature = "anhoku")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x0d8f62a2 ^ profile_hash_delta
        );
        assert_eq!(DONOR_SINGLE_REAL_FEATURES, 1_620);
        assert_eq!(DONOR_RECEIVER_PAIR_V2_REAL_FEATURES, 16_200);
        assert_eq!(
            HALFKAV2_DONOR_RECEIVER_PAIR_V2_NETWORK_HASH,
            0xd0bd8e2b ^ profile_hash_delta
        );
        assert_eq!(donor_receiver_pair_v2_stats().v1_real_features, 152_523);
        assert_eq!(donor_receiver_pair_v2_stats().v2_real_features, 167_103);
        assert_eq!(
            donor_receiver_pair_v2_stats().feature_increase_percent_x100,
            955
        );
        #[cfg(feature = "taimen")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x22478c02 ^ profile_hash_delta
        );
        #[cfg(feature = "haimen")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x8f59f6b3 ^ profile_hash_delta
        );
        #[cfg(feature = "neko")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x37265e1e ^ profile_hash_delta
        );
        #[cfg(feature = "nekoneko")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x4ce2016d ^ profile_hash_delta
        );
        #[cfg(feature = "yokoneko")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0xea6e7592 ^ profile_hash_delta
        );
        #[cfg(feature = "yokonekoneko")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0xaea1f4cd ^ profile_hash_delta
        );
        #[cfg(feature = "tenkyo")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x7ed77717 ^ profile_hash_delta
        );
        #[cfg(feature = "tenjiku")]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x1bd8cb2f ^ profile_hash_delta
        );
        #[cfg(not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        )))]
        assert_eq!(
            HALFKAV2_DONOR_SINGLE_NETWORK_HASH,
            0x6b65fdd7 ^ profile_hash_delta
        );
        assert_eq!(
            HALFKAV2_DONOR_PAIR_NETWORK_HASH,
            0x93d7ef28 ^ profile_hash_delta
        );
        #[cfg(feature = "anki")]
        assert_eq!(
            HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH,
            0xbae05a59 ^ profile_hash_delta
        );
        #[cfg(not(feature = "anki"))]
        assert_eq!(
            HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH,
            0x5bf765a4 ^ profile_hash_delta
        );
    }

    #[test]
    fn rejects_the_other_transformer_width_profile() {
        let other_width = if NNUE_TRANSFORMER_WIDTH == 256 {
            512
        } else {
            256
        };
        let other_hash = network_hash_for_transformer_width(HALFKAV2_FEATURE_SET_HASH, other_width);
        assert_ne!(other_hash, HALFKAV2_NETWORK_HASH);

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&other_hash.to_le_bytes());
        let error = NnueModel::from_bytes(&bytes).unwrap_err().to_string();
        assert!(error.contains("unexpected NNUE hash"), "{error}");
    }

    #[test]
    fn single_donor_hash_is_accepted_only_by_single_donor_builds() {
        #[cfg(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        ))]
        assert_eq!(
            FeatureFamily::from_network_hash(HALFKAV2_DONOR_SINGLE_NETWORK_HASH),
            Some(FeatureFamily::HalfKAv2DonorSingle)
        );

        #[cfg(not(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        )))]
        assert_eq!(
            FeatureFamily::from_network_hash(HALFKAV2_DONOR_SINGLE_NETWORK_HASH),
            None
        );
    }

    #[test]
    fn knight8_donor_hash_is_accepted_only_by_anki_builds() {
        #[cfg(feature = "anki")]
        assert_eq!(
            FeatureFamily::from_network_hash(HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH),
            Some(FeatureFamily::HalfKAv2DonorKnight8)
        );

        #[cfg(not(feature = "anki"))]
        assert_eq!(
            FeatureFamily::from_network_hash(HALFKAV2_DONOR_KNIGHT8_NETWORK_HASH),
            None
        );
    }

    #[test]
    fn maps_shogi_squares_to_variant_indices() {
        assert_eq!(variant_square(Square::A9), 72);
        assert_eq!(variant_square(Square::I1), 8);
        assert_eq!(variant_square(Square::A1), 80);
        assert_eq!(variant_square(Square::I9), 0);
    }

    #[test]
    fn orients_white_perspective_by_rank_flip() {
        assert_eq!(orient_square(Square::A9, Color::Black), 72);
        assert_eq!(orient_square(Square::A9, Color::White), 0);
        assert_eq!(orient_square(Square::A1, Color::Black), 80);
        assert_eq!(orient_square(Square::A1, Color::White), 8);
    }

    #[cfg(feature = "annan")]
    #[test]
    fn single_donor_family_marks_annan_donor_piece() {
        let board = Board::from_sfen("4k4/9/9/9/4R4/4B4/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::Black, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn single_donor_family_marks_anhoku_donor_piece() {
        let board = Board::from_sfen("4k4/9/9/4B4/4R4/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::Black, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "taimen")]
    #[test]
    fn single_donor_family_marks_taimen_enemy_front_donor() {
        // Black Rook on E5 with an enemy (White) Bishop directly in front: the
        // donor feature records the Bishop's movement on the Rook's square, keyed on
        // the donor's (White) color plane to match the C++ training overlay.
        let board = Board::from_sfen("4k4/9/9/4b4/4R4/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::White, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "haimen")]
    #[test]
    fn single_donor_family_marks_haimen_enemy_back_donor() {
        // Black Rook on E5 with an enemy (White) Bishop directly behind: the donor
        // feature records the Bishop's movement on the Rook's square, keyed on the
        // donor's (White) color plane to match the C++ training overlay.
        let board = Board::from_sfen("4k4/9/9/9/4R4/4b4/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::White, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "neko")]
    #[test]
    fn single_donor_family_marks_neko_vertical_partner() {
        // Black Rook (E5) above a Black Bishop (F5): a friendly vertical run, so
        // the Rook's square records the Bishop's (its partner's) movement.
        let board = Board::from_sfen("4k4/9/9/9/4R4/4B4/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::Black, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "nekoneko")]
    #[test]
    fn single_donor_family_marks_nekoneko_enemy_partner() {
        // Black Rook (E5) above a White Bishop (F5): runs span both colors, so the
        // Rook adopts the enemy Bishop's movement, keyed on the partner's (White)
        // color plane to match the C++ training overlay.
        let board = Board::from_sfen("4k4/9/9/9/4R4/4b4/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::White, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "yokoneko")]
    #[test]
    fn single_donor_family_marks_yokoneko_horizontal_partner() {
        // Black Rook (E5) next to a Black Bishop (E4) along rank E.
        let board = Board::from_sfen("4k4/9/9/9/4RB3/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::Black, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "yokonekoneko")]
    #[test]
    fn single_donor_family_marks_yokonekoneko_enemy_partner() {
        // Black Rook (E5) next to a White Bishop (E4) along rank E: the Rook adopts
        // the enemy Bishop's movement, keyed on the partner's (White) color plane to
        // match the C++ training overlay.
        let board = Board::from_sfen("4k4/9/9/9/4Rb3/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorSingle,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::White, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == expected));
    }

    #[cfg(feature = "antouzai")]
    #[test]
    fn pair_donor_family_preserves_slot_order() {
        let board = Board::from_sfen("4k4/9/9/9/3SRB3/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorPair,
        );
        let left = HALFKAV2_REAL_FEATURES
            + donor_pair_feature_index(Color::Black, Color::Black, 0, Piece::Silver, Square::E5);
        let right = HALFKAV2_REAL_FEATURES
            + donor_pair_feature_index(Color::Black, Color::Black, 1, Piece::Bishop, Square::E5);
        assert!(features.iter().any(|&index| index == left));
        assert!(features.iter().any(|&index| index == right));
    }

    #[test]
    fn pair_donor_family_uses_slot_major_stride() {
        let own_slot0 =
            donor_pair_feature_index(Color::Black, Color::Black, 0, Piece::Gold, Square::E5);
        let enemy_slot0 =
            donor_pair_feature_index(Color::Black, Color::White, 0, Piece::Gold, Square::E5);
        let own_slot1 =
            donor_pair_feature_index(Color::Black, Color::Black, 1, Piece::Gold, Square::E5);

        assert_eq!(enemy_slot0 - own_slot0, PIECE_TYPE_COUNT * SQUARES);
        assert_eq!(
            own_slot1 - own_slot0,
            PIECE_TYPE_COUNT * Color::NUM * SQUARES
        );
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn receiver_pair_v2_index_matches_trainer_layout() {
        let own_pawn = donor_receiver_pair_v2_feature_index(
            Color::Black,
            Color::Black,
            Piece::Pawn,
            Piece::Bishop,
            Square::E5,
        );
        let enemy_pawn = donor_receiver_pair_v2_feature_index(
            Color::Black,
            Color::White,
            Piece::Pawn,
            Piece::Bishop,
            Square::E5,
        );
        let own_lance = donor_receiver_pair_v2_feature_index(
            Color::Black,
            Color::Black,
            Piece::Lance,
            Piece::Bishop,
            Square::E5,
        );
        let own_rook_effective = donor_receiver_pair_v2_feature_index(
            Color::Black,
            Color::Black,
            Piece::Pawn,
            Piece::Rook,
            Square::E5,
        );
        assert_eq!(donor_receiver_pair_v2_index_components(40, 0, 0, 4), 6520);
        assert_eq!(donor_receiver_pair_v2_index_components(40, 1, 0, 4), 6601);
        assert_eq!(donor_receiver_pair_v2_index_components(40, 0, 1, 4), 6682);
        assert_eq!(donor_receiver_pair_v2_index_components(40, 0, 0, 5), 8140);
        assert_eq!(own_pawn, 688);
        assert_eq!(enemy_pawn, 769);
        assert_eq!(own_lance, 850);
        assert_eq!(own_rook_effective, 2308);
        assert_eq!(enemy_pawn - own_pawn, SQUARES);
        assert_eq!(own_lance - own_pawn, Color::NUM * SQUARES);
        assert_eq!(
            own_rook_effective - own_pawn,
            (piece_slot(Piece::Rook) - piece_slot(Piece::Bishop))
                * PIECE_TYPE_COUNT
                * Color::NUM
                * SQUARES
        );
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn receiver_pair_v2_marks_native_and_effective_types() {
        let board = Board::from_sfen("4k4/9/9/4B4/4R4/9/9/9/4K4 b - 1").unwrap();
        let features = active_features(
            &board,
            Color::Black,
            board.king(Color::Black),
            FeatureFamily::HalfKAv2DonorReceiverPairV2,
        );
        let expected = HALFKAV2_REAL_FEATURES
            + donor_receiver_pair_v2_feature_index(
                Color::Black,
                Color::Black,
                Piece::Rook,
                Piece::Bishop,
                Square::E5,
            );
        assert!(features.iter().any(|&index| index == expected));
        let v1_index = HALFKAV2_REAL_FEATURES
            + donor_single_feature_index(Color::Black, Color::Black, Piece::Bishop, Square::E5);
        assert!(!features.iter().any(|&index| index == v1_index));
    }

    #[test]
    fn knight8_donor_family_uses_slot_major_stride() {
        let own_slot0 =
            donor_knight8_feature_index(Color::Black, Color::Black, 0, Piece::Gold, Square::E5);
        let enemy_slot0 =
            donor_knight8_feature_index(Color::Black, Color::White, 0, Piece::Gold, Square::E5);
        let own_slot1 =
            donor_knight8_feature_index(Color::Black, Color::Black, 1, Piece::Gold, Square::E5);

        assert_eq!(enemy_slot0 - own_slot0, PIECE_TYPE_COUNT * SQUARES);
        assert_eq!(
            own_slot1 - own_slot0,
            PIECE_TYPE_COUNT * Color::NUM * SQUARES
        );
    }

    #[test]
    fn knight8_donor_family_uses_clockwise_slot_order() {
        assert_eq!(
            knight8_donor_candidate_squares(Color::Black, Square::E5),
            [
                Some(Square::C6),
                Some(Square::C4),
                Some(Square::D3),
                Some(Square::F3),
                Some(Square::G4),
                Some(Square::G6),
                Some(Square::F7),
                Some(Square::D7),
            ]
        );
    }

    #[test]
    fn incremental_matches_full_for_quiet_move() {
        assert_single_move_matches_full(haitaka::SFEN_STARTPOS, "7g7f");
    }

    #[test]
    fn incremental_matches_full_for_capture() {
        assert_single_move_matches_full("9/9/k8/9/4Rr3/9/9/9/4K4 b - 1", "5e4e");
    }

    #[test]
    fn incremental_matches_full_for_promotion() {
        assert_single_move_matches_full("k8/4P4/9/9/9/9/9/9/4K4 b - 1", "5b5a+");
    }

    #[test]
    fn incremental_matches_full_for_drop() {
        assert_single_move_matches_full("4k4/9/9/9/9/9/9/9/4K4 b P 1", "P*5h");
    }

    #[test]
    fn incremental_matches_full_for_king_move() {
        assert_single_move_matches_full("4k4/9/9/9/9/9/9/9/4K4 b - 1", "5i5h");
    }

    #[test]
    fn deterministic_sequence_matches_full_from_start_position() {
        deterministic_rollout_matches_full(Board::startpos(), 24);
    }

    #[test]
    fn deterministic_sequence_matches_full_from_handicap_position() {
        deterministic_rollout_matches_full(
            Board::from_sfen(haitaka::SFEN_6PIECE_HANDICAP).unwrap(),
            16,
        );
    }

    #[test]
    fn random_rollouts_match_full_refresh() {
        let Some(model) = load_test_nnue() else {
            return;
        };

        let mut rng = rng();
        for _ in 0..16 {
            let mut board = Board::startpos();
            let mut state = model.build_position_state_full(&board);

            for _ in 0..32 {
                let moves = collect_legal_moves(&board);
                let Some(&mv) = moves.choose(&mut rng) else {
                    break;
                };

                let mut child = board.clone();
                child.play_unchecked(mv);
                let incremental = model.apply_move(&board, &child, &state, mv);
                let full_refresh = model.build_position_state_full(&child);
                assert_eq!(incremental, full_refresh);
                assert_eq!(
                    model.evaluate_from_state(&child, &incremental),
                    model.evaluate_full_refresh(&child)
                );

                board = child;
                state = incremental;
            }
        }
    }

    /// The donor family compiled into this build. Single-donor and pair-donor
    /// families are feature-gated; knight-8 donor is available in the default
    /// build.
    fn active_donor_family() -> FeatureFamily {
        #[cfg(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        ))]
        {
            FeatureFamily::HalfKAv2DonorSingle
        }
        #[cfg(all(
            not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            )),
            feature = "antouzai"
        ))]
        {
            FeatureFamily::HalfKAv2DonorPair
        }
        #[cfg(all(
            not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku"
            )),
            not(feature = "antouzai")
        ))]
        {
            FeatureFamily::HalfKAv2DonorKnight8
        }
    }

    #[test]
    fn active_donor_family_matches_build() {
        let family = active_donor_family();
        #[cfg(any(
            feature = "annan",
            feature = "anhoku",
            feature = "taimen",
            feature = "haimen",
            feature = "neko",
            feature = "nekoneko",
            feature = "yokoneko",
            feature = "yokonekoneko",
            feature = "tenkyo",
            feature = "tenjiku"
        ))]
        assert_eq!(family, FeatureFamily::HalfKAv2DonorSingle);
        #[cfg(all(
            not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku",
                feature = "anki"
            )),
            feature = "antouzai"
        ))]
        assert_eq!(family, FeatureFamily::HalfKAv2DonorPair);
        #[cfg(all(
            not(any(
                feature = "annan",
                feature = "anhoku",
                feature = "taimen",
                feature = "haimen",
                feature = "neko",
                feature = "nekoneko",
                feature = "yokoneko",
                feature = "yokonekoneko",
                feature = "tenkyo",
                feature = "tenjiku"
            )),
            not(feature = "antouzai")
        ))]
        assert_eq!(family, FeatureFamily::HalfKAv2DonorKnight8);
    }

    /// Deterministic small-magnitude pseudo-random weight (splitmix64), kept in
    /// `[-8, 8]` so accumulator sums stay well within `i16` (the debug-only
    /// overflow assert in `add_i16` would otherwise fire on large synthetic
    /// weights). Distinct per index, so a wrong feature index yields a
    /// detectably different accumulator.
    fn pseudo_weight(x: u64) -> i16 {
        let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z % 17) as i16 - 8
    }

    /// Builds an `NnueModel` for `family` with synthetic transformer weights.
    /// `buckets` is empty because neither `apply_move` nor
    /// `build_position_state_full` touches the bucket networks.
    fn synthetic_donor_model(family: FeatureFamily) -> NnueModel {
        let num_features = family.num_real_features();
        let biases = (0..TRANSFORMED_FEATURE_DIMENSIONS)
            .map(|i| pseudo_weight(i as u64))
            .collect::<Vec<_>>();
        let weights = (0..TRANSFORMED_FEATURE_DIMENSIONS * num_features)
            .map(|i| pseudo_weight(0x1000_0000 ^ i as u64))
            .collect::<Vec<_>>();
        let psqt_weights = (0..PSQT_BUCKETS * num_features)
            .map(|i| i32::from(pseudo_weight(0x2000_0000 ^ i as u64)))
            .collect::<Vec<_>>();

        NnueModel {
            evaluation_multiplier: 1,
            description: "synthetic-donor".to_string(),
            family,
            transformer: FeatureTransformer {
                biases,
                weights,
                psqt_weights,
            },
            buckets: Vec::new(),
        }
    }

    /// 増殖将棋 adds two copies per capture and 人間将棋 tracks unmoved pieces; both
    /// must update incrementally to the same accumulator as a full refresh.
    #[test]
    #[cfg(any(feature = "zoshoku", feature = "ningenshogi"))]
    fn growing_hands_and_unmoved_pieces_update_incrementally() {
        let model = synthetic_donor_model(FeatureFamily::KingFreeA);
        let mut seed = 0x9e37_79b9u32;
        let (mut largest_hand, mut fewest_unmoved) = (0, usize::MAX);
        for _ in 0..16 {
            let mut board = Board::startpos();
            let mut state = model.build_position_state_full(&board);
            for _ in 0..400 {
                let mut moves = Vec::new();
                board.generate_moves(|m| {
                    moves.extend(m);
                    false
                });
                // Prefer captures, so the hands outgrow their rows.
                let captures: Vec<_> = moves
                    .iter()
                    .copied()
                    .filter(|m| matches!(m, Move::BoardMove { to, .. } if board.piece_on(*to).is_some()))
                    .collect();
                let pool = if captures.is_empty() {
                    &moves
                } else {
                    &captures
                };
                if pool.is_empty() {
                    break;
                }
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let mv = pool[(seed >> 8) as usize % pool.len()];
                let mut child = board.clone();
                child.play_unchecked(mv);
                if !child.has(Color::Black, Piece::King) || !child.has(Color::White, Piece::King) {
                    break;
                }
                let next = model.apply_move(&board, &child, &state, mv);
                assert_eq!(
                    next,
                    model.build_position_state_full(&child),
                    "{board} {mv}"
                );
                largest_hand = largest_hand.max(child.num_in_hand(Color::Black, Piece::Pawn));
                #[cfg(feature = "ningenshogi")]
                {
                    let active = active_features(
                        &child,
                        Color::White,
                        child.king(Color::White),
                        FeatureFamily::KingFreeA,
                    );
                    let unmoved = active
                        .iter()
                        .filter(|&&row| row >= KING_FREE_BASE_FEATURES)
                        .count();
                    assert_eq!(unmoved, child.unmoved_pieces().len() as usize);
                    fewest_unmoved = fewest_unmoved.min(unmoved);
                }
                board = child;
                state = next;
            }
        }
        if cfg!(feature = "zoshoku") {
            assert!(largest_hand > 18, "{largest_hand}");
        } else {
            assert!(fewest_unmoved < 20, "{fewest_unmoved}");
        }
    }

    #[test]
    #[cfg(not(feature = "zoshoku"))]
    fn hand_rules_incremental_matches_full_inventory_updates() {
        let model = if let Some(path) = std::env::var_os("HAITAKA_HAND_SMOKE_MODEL") {
            NnueModel::from_bytes(&std::fs::read(path).unwrap()).unwrap()
        } else {
            synthetic_donor_model(FeatureFamily::HalfKAv2)
        };
        let hand = if cfg!(feature = "share") {
            "Pp"
        } else if cfg!(any(feature = "babanuki", feature = "suika")) {
            "P"
        } else {
            "-"
        };
        let mut board = Board::from_sfen(&format!("8k/9/9/4p4/4R4/9/9/9/K8 b {hand} 1")).unwrap();
        let mut state = model.build_position_state_full(&board);
        let capture = "5e5d".parse().unwrap();
        let mut child = board.clone();
        child.play(capture);
        let actual = model.apply_move(&board, &child, &state, capture);
        assert_eq!(actual, model.build_position_state_full(&child));
        board = child;
        state = actual;
        if cfg!(feature = "share") {
            let drop = "P*4f".parse().unwrap();
            let mut child = board.clone();
            child.play(drop);
            assert_eq!(
                model.apply_move(&board, &child, &state, drop),
                model.build_position_state_full(&child)
            );
        }
        if cfg!(feature = "nakamaware") {
            let board = Board::from_sfen("8k/9/9/4P4/4R4/9/9/9/K8 b - 1").unwrap();
            let mut child = board.clone();
            child.play(capture);
            assert_eq!(
                model.apply_move(
                    &board,
                    &child,
                    &model.build_position_state_full(&board),
                    capture
                ),
                model.build_position_state_full(&child)
            );
        }
        if cfg!(feature = "suika") {
            let board = Board::from_sfen("8k/9/9/4p4/4R4/9/9/9/K8 b GSNLP 1").unwrap();
            let mut child = board.clone();
            child.play(capture);
            assert_eq!(child.num_in_hand(Color::Black, Piece::Bishop), 1);
            assert_eq!(
                model.apply_move(
                    &board,
                    &child,
                    &model.build_position_state_full(&board),
                    capture
                ),
                model.build_position_state_full(&child)
            );
        }
    }

    fn assert_donor_rollout_matches_full(model: &NnueModel, mut board: Board, moves: &[Move]) {
        let mut state = model.build_position_state_full(&board);
        for &mv in moves {
            let mut child = board.clone();
            child.play_unchecked(mv);
            let incremental = model.apply_move(&board, &child, &state, mv);
            let full = model.build_position_state_full(&child);
            assert_eq!(
                incremental, full,
                "incremental donor update diverged from full refresh on move {mv}"
            );
            board = child;
            state = incremental;
        }
    }

    #[test]
    fn donor_incremental_matches_full_refresh_deterministic() {
        let family = active_donor_family();
        let model = synthetic_donor_model(family);

        let mut board = Board::startpos();
        let mut moves = Vec::new();
        for _ in 0..48 {
            let mut legal = collect_legal_moves(&board);
            if legal.is_empty() {
                break;
            }
            legal.sort_unstable_by_key(|mv| mv.to_string());
            let mv = legal[0];
            moves.push(mv);
            board.play_unchecked(mv);
        }

        assert_donor_rollout_matches_full(&model, Board::startpos(), &moves);
    }

    #[test]
    fn donor_incremental_matches_full_refresh_random_rollouts() {
        let family = active_donor_family();
        let model = synthetic_donor_model(family);
        let mut rng = rng();

        for _ in 0..8 {
            let mut board = Board::startpos();
            let mut moves = Vec::new();
            for _ in 0..40 {
                let legal = collect_legal_moves(&board);
                let Some(&mv) = legal.choose(&mut rng) else {
                    break;
                };
                board.play_unchecked(mv);
                // Capture-King rules end when a King is taken; the search does not
                // update the network for that move.
                if Color::ALL
                    .iter()
                    .any(|&c| board.colored_pieces(c, Piece::King).is_empty())
                {
                    break;
                }
                moves.push(mv);
            }
            // Captures, promotions, drops, king moves, and donor adjacency all
            // arise naturally over a deep variant rollout.
            assert_donor_rollout_matches_full(&model, Board::startpos(), &moves);
        }
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "antouzai",
        feature = "anki"
    ))]
    #[test]
    fn king_free_incremental_matches_full_refresh_random_rollouts() {
        let model = synthetic_donor_model(KING_FREE_BUILD_FAMILY);
        let mut rng = StdRng::seed_from_u64(0x6b66_2026);
        for _ in 0..16 {
            let mut board = Board::startpos();
            let mut moves = Vec::new();
            for _ in 0..60 {
                let legal = collect_legal_moves(&board);
                let Some(&mv) = legal.choose(&mut rng) else {
                    break;
                };
                moves.push(mv);
                board.play_unchecked(mv);
            }
            assert_donor_rollout_matches_full(&model, Board::startpos(), &moves);
        }
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "antouzai",
        feature = "anki"
    ))]
    #[test]
    fn king_free_features_separate_kings_and_place_donor_block() {
        let board = Board::startpos();
        for perspective in [Color::Black, Color::White] {
            let rows = king_free_active_feature_indices(&board, perspective);
            assert!(rows.iter().all(|&r| r < KING_FREE_BUILD_FEATURES));
            let base: Vec<_> = rows
                .iter()
                .copied()
                .filter(|&r| r < KING_FREE_BASE_FEATURES)
                .collect();
            assert_eq!(base.len(), 40, "one base row per piece at startpos");
            let mut unique = base.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), 40, "king-free base rows must not collide");
            let enemy_king: Vec<_> = base
                .iter()
                .filter(|&&r| (KING_FREE_ENEMY_KING_OFFSET..KING_FREE_BASE_FEATURES).contains(&r))
                .collect();
            assert_eq!(enemy_king.len(), 1);
            let own_king_plane = 2 * piece_slot(Piece::King) * SQUARES;
            assert_eq!(
                base.iter()
                    .filter(|&&r| (own_king_plane..own_king_plane + SQUARES).contains(&r))
                    .count(),
                1
            );
        }
    }

    #[cfg(any(
        feature = "annan",
        feature = "anhoku",
        feature = "taimen",
        feature = "haimen",
        feature = "neko",
        feature = "nekoneko",
        feature = "yokoneko",
        feature = "yokonekoneko",
        feature = "tenkyo",
        feature = "tenjiku",
        feature = "antouzai",
        feature = "anki"
    ))]
    #[test]
    fn king_free_serialized_network_round_trips() {
        let family = KING_FREE_BUILD_FAMILY;
        let rows = family.num_real_features();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&network_hash(family.feature_set_hash()).to_le_bytes());
        let description = b"king-free test";
        bytes.extend_from_slice(&(description.len() as u32).to_le_bytes());
        bytes.extend_from_slice(description);
        bytes.extend_from_slice(&family.feature_transformer_hash().to_le_bytes());
        bytes.extend(std::iter::repeat_n(0u8, TRANSFORMED_FEATURE_DIMENSIONS * 2));
        bytes.extend(std::iter::repeat_n(
            0u8,
            TRANSFORMED_FEATURE_DIMENSIONS * rows * 2,
        ));
        // PSQT: one pawn-sized row for the own pawn plane, bucket-independent.
        let own_pawn_row = 2 * piece_slot(Piece::Pawn) * SQUARES;
        for row in 0..rows {
            for _ in 0..PSQT_BUCKETS {
                let value: i32 = if (own_pawn_row..own_pawn_row + SQUARES).contains(&row) {
                    960
                } else {
                    0
                };
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        for _ in 0..LAYER_STACKS {
            bytes.extend_from_slice(&OUTPUT_LAYER_HASH.to_le_bytes());
            for (outputs, padded) in [
                (
                    HIDDEN_LAYER_1_DIMENSIONS,
                    FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS,
                ),
                (
                    HIDDEN_LAYER_2_DIMENSIONS,
                    PADDED_HIDDEN_LAYER_2_INPUT_DIMENSIONS,
                ),
                (OUTPUT_LAYER_DIMENSIONS, PADDED_OUTPUT_INPUT_DIMENSIONS),
            ] {
                bytes.extend(std::iter::repeat_n(0u8, outputs * 4 + outputs * padded));
            }
        }
        let model = NnueModel::from_bytes(&bytes).expect("king-free network must load");
        assert_eq!(model.feature_family_name(), family.name());
        // Equal pawn counts at startpos: psqt cancels.
        assert_eq!(model.evaluate(&Board::startpos()), 0);
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(NnueModel::from_bytes(&truncated).is_err());
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn king_zone9_incremental_matches_full_refresh_random_rollouts() {
        // Random play walks kings across zones, exercising both the in-zone
        // delta path and the zone-change refresh path.
        let model = synthetic_donor_model(FeatureFamily::KingZone9ADonorSingle);
        let mut rng = StdRng::seed_from_u64(0x6b7a_2026);
        let mut zone_changes = 0;
        for _ in 0..24 {
            let mut board = Board::startpos();
            let mut moves = Vec::new();
            for _ in 0..80 {
                let legal = collect_legal_moves(&board);
                let Some(&mv) = legal.choose(&mut rng) else {
                    break;
                };
                let before = [Color::Black, Color::White]
                    .map(|c| king_offset(FeatureFamily::KingZone9ADonorSingle, board.king(c), c));
                moves.push(mv);
                board.play_unchecked(mv);
                let after = [Color::Black, Color::White]
                    .map(|c| king_offset(FeatureFamily::KingZone9ADonorSingle, board.king(c), c));
                zone_changes += (before != after) as usize;
            }
            assert_donor_rollout_matches_full(&model, Board::startpos(), &moves);
        }
        assert!(zone_changes > 0, "rollouts must cross a king zone");
    }

    #[test]
    fn king_zones_partition_the_board() {
        let mut counts = [0usize; KING_ZONES];
        for square in 0..SQUARES {
            counts[king_zone(square)] += 1;
        }
        // back rank and second rank: 3 squares per zone; the rest: 21.
        assert_eq!(counts, [3, 3, 3, 3, 3, 3, 21, 21, 21]);
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn king_zone9_rows_are_king_free_rows_shifted_by_zone() {
        // At startpos each king sits on the centre file of its back rank
        // (zone 1 from its own perspective), so every KingZone9 row is the
        // KingFreeA row shifted into zone 1 and the donor block re-based.
        let board = Board::startpos();
        for perspective in [Color::Black, Color::White] {
            let free = king_free_donor_single_active_feature_indices(&board, perspective);
            let zoned = king_zone9_donor_single_active_feature_indices(&board, perspective);
            let expected: Vec<_> = free
                .iter()
                .map(|&r| {
                    if r < KING_FREE_BASE_FEATURES {
                        r + KING_FREE_BASE_FEATURES
                    } else {
                        r - KING_FREE_BASE_FEATURES + KING_ZONE_BASE_FEATURES
                    }
                })
                .collect();
            assert_eq!(zoned, expected);
            assert!(
                zoned
                    .iter()
                    .all(|&r| r < KING_ZONE9_A_DONOR_SINGLE_FEATURES)
            );
        }
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn king_zone9_serialized_network_round_trips() {
        let family = FeatureFamily::KingZone9ADonorSingle;
        let rows = family.num_real_features();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&KING_ZONE9_A_DONOR_SINGLE_NETWORK_HASH.to_le_bytes());
        let description = b"king-zone9 test";
        bytes.extend_from_slice(&(description.len() as u32).to_le_bytes());
        bytes.extend_from_slice(description);
        bytes.extend_from_slice(&family.feature_transformer_hash().to_le_bytes());
        bytes.extend(std::iter::repeat_n(0u8, TRANSFORMED_FEATURE_DIMENSIONS * 2));
        bytes.extend(std::iter::repeat_n(
            0u8,
            TRANSFORMED_FEATURE_DIMENSIONS * rows * 2,
        ));
        for _ in 0..rows * PSQT_BUCKETS {
            bytes.extend_from_slice(&0i32.to_le_bytes());
        }
        for _ in 0..LAYER_STACKS {
            bytes.extend_from_slice(&OUTPUT_LAYER_HASH.to_le_bytes());
            for (outputs, padded) in [
                (
                    HIDDEN_LAYER_1_DIMENSIONS,
                    FEATURE_TRANSFORMER_OUTPUT_DIMENSIONS,
                ),
                (
                    HIDDEN_LAYER_2_DIMENSIONS,
                    PADDED_HIDDEN_LAYER_2_INPUT_DIMENSIONS,
                ),
                (OUTPUT_LAYER_DIMENSIONS, PADDED_OUTPUT_INPUT_DIMENSIONS),
            ] {
                bytes.extend(std::iter::repeat_n(0u8, outputs * 4 + outputs * padded));
            }
        }
        let model = NnueModel::from_bytes(&bytes).expect("king-zone9 network must load");
        assert_eq!(
            model.feature_family_name(),
            KING_ZONE9_A_DONOR_SINGLE_FEATURE_NAME
        );
        assert_eq!(model.evaluate(&Board::startpos()), 0);
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(NnueModel::from_bytes(&truncated).is_err());
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn receiver_pair_v2_incremental_matches_full_refresh_random_rollouts() {
        let model = synthetic_donor_model(FeatureFamily::HalfKAv2DonorReceiverPairV2);
        let mut rng = StdRng::seed_from_u64(0x11a0_2026);
        for _ in 0..4 {
            let mut board = Board::startpos();
            let mut moves = Vec::new();
            for _ in 0..24 {
                let legal = collect_legal_moves(&board);
                let Some(&mv) = legal.choose(&mut rng) else {
                    break;
                };
                moves.push(mv);
                board.play_unchecked(mv);
            }
            assert_donor_rollout_matches_full(&model, Board::startpos(), &moves);
        }
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn migration_rejects_wrong_family_and_malformed_source() {
        let mut wrong = Vec::new();
        wrong.extend_from_slice(&VERSION.to_le_bytes());
        wrong.extend_from_slice(&HALFKAV2_NETWORK_HASH.to_le_bytes());
        let error = migrate_donor_single_to_receiver_pair_v2(&wrong)
            .unwrap_err()
            .to_string();
        assert!(error.contains("requires HalfKAv2^+DonorSingleEff"));

        let mut truncated = Vec::new();
        truncated.extend_from_slice(&VERSION.to_le_bytes());
        truncated.extend_from_slice(&HALFKAV2_DONOR_SINGLE_NETWORK_HASH.to_le_bytes());
        let error = migrate_donor_single_to_receiver_pair_v2(&truncated)
            .unwrap_err()
            .to_string();
        assert!(error.contains("unexpected end of NNUE file"));
    }

    #[cfg(feature = "anhoku")]
    #[test]
    fn migration_copies_each_v1_row_into_every_native_slice() {
        let mut rows = vec![0u8; HALFKAV2_REAL_FEATURES + DONOR_SINGLE_REAL_FEATURES];
        for (index, value) in rows[HALFKAV2_REAL_FEATURES..].iter_mut().enumerate() {
            *value = (index % 251) as u8;
        }
        let mut expanded = Vec::new();
        append_v2_transformer_rows(&mut expanded, &rows, 1);
        assert_eq!(
            expanded.len(),
            HALFKAV2_REAL_FEATURES + DONOR_RECEIVER_PAIR_V2_REAL_FEATURES
        );
        assert_eq!(
            &expanded[..HALFKAV2_REAL_FEATURES],
            &rows[..HALFKAV2_REAL_FEATURES]
        );
        for effective_type in 0..PIECE_TYPE_COUNT {
            for receiver_type in 0..PIECE_TYPE_COUNT {
                for relative_color in 0..Color::NUM {
                    for square in [0, 17, 80] {
                        let old = square
                            + effective_type * SQUARES
                            + relative_color * PIECE_TYPE_COUNT * SQUARES;
                        let new = square
                            + relative_color * SQUARES
                            + receiver_type * Color::NUM * SQUARES
                            + effective_type * PIECE_TYPE_COUNT * Color::NUM * SQUARES;
                        assert_eq!(
                            expanded[HALFKAV2_REAL_FEATURES + new],
                            rows[HALFKAV2_REAL_FEATURES + old]
                        );
                    }
                }
            }
        }
    }
}

#[cfg(all(
    test,
    feature = "plain-king-free",
    not(feature = "donor-category"),
    not(target_arch = "wasm32")
))]
mod small_board_tests {
    use super::*;
    use rand::prelude::IndexedRandom;
    use rand::{SeedableRng, rngs::StdRng};

    /// Deterministic in-memory KingFreeA transformer (no output buckets).
    fn sentinel() -> NnueModel {
        let family = FeatureFamily::KingFreeA;
        let rows = family.num_real_features();
        let mut weights = vec![0i16; TRANSFORMED_FEATURE_DIMENSIONS * rows];
        let mut psqt_weights = vec![0i32; PSQT_BUCKETS * rows];
        for row in 0..rows {
            for dimension in 0..8 {
                let signature = r1_sentinel_mix((row as u64) ^ ((dimension as u64) << 48));
                weights[row * TRANSFORMED_FEATURE_DIMENSIONS + dimension] =
                    (signature % 63) as i16 - 31;
                psqt_weights[row * PSQT_BUCKETS + dimension] =
                    (signature % 131_071) as i32 - 65_535;
            }
        }
        NnueModel {
            evaluation_multiplier: 1,
            description: "small-board sentinel".to_string(),
            family,
            transformer: FeatureTransformer {
                biases: vec![0; TRANSFORMED_FEATURE_DIMENSIONS],
                weights,
                psqt_weights,
            },
            buckets: Vec::new(),
        }
    }

    #[test]
    fn geometry_follows_the_compiled_board() {
        assert_eq!(SQUARES, Square::NUM);
        assert_eq!(
            KING_FREE_A_BASE_FEATURES,
            (2 * PIECE_TYPE_COUNT - 1) * SQUARES + 2 * (PIECE_TYPE_COUNT - 1) * POCKETS + SQUARES
        );
        let inventory: usize = <haitaka::SelectedRule as RuleSpec>::INVENTORY
            .iter()
            .map(|&n| n as usize)
            .sum();
        assert_eq!(MAX_PIECES, inventory + 2);
        assert_eq!(bucket_for_board(&Board::startpos()), {
            let on_board = Board::startpos().occupied().len() as usize;
            ((on_board - 1) * PSQT_BUCKETS / MAX_PIECES).min(PSQT_BUCKETS - 1)
        });
        // Every oriented square stays inside the board for both perspectives.
        for &square in &Square::ALL {
            for color in Color::ALL {
                assert!(orient_square(square, color) < SQUARES);
            }
        }
    }

    #[test]
    fn incremental_updates_match_full_refresh_over_random_games() {
        let model = sentinel();
        let mut rng = StdRng::seed_from_u64(0x5eed);
        let mut checked = 0usize;
        for _ in 0..300 {
            let mut board = Board::startpos();
            let mut state = model.build_position_state_full(&board);
            for _ in 0..160 {
                if board.status() != haitaka::GameStatus::Ongoing {
                    break;
                }
                let mut moves = Vec::new();
                board.generate_moves(|piece_moves| {
                    moves.extend(piece_moves);
                    false
                });
                let Some(&mv) = moves.choose(&mut rng) else {
                    break;
                };
                let mut child = board.clone();
                child.play_unchecked(mv);
                // Capture-King rules (nakamaware, suika) end when a King is taken; the
                // search does not update the network for that child either.
                if Color::ALL
                    .iter()
                    .any(|&c| child.colored_pieces(c, Piece::King).is_empty())
                {
                    break;
                }
                state = model.apply_move(&board, &child, &state, mv);
                assert_eq!(state, model.build_position_state_full(&child), "after {mv}");
                board = child;
                checked += 1;
            }
        }
        assert!(checked > 5_000, "only {checked} moves checked");
    }

    #[cfg(any(feature = "small-board", feature = "heian"))]
    #[test]
    fn nine_by_nine_networks_are_rejected() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&HALFKAV2_NETWORK_HASH.to_le_bytes());
        let error = NnueModel::from_bytes(&bytes).unwrap_err().to_string();
        assert!(error.contains("NNUE_UNSUPPORTED_RULESET"), "{error}");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&KING_FREE_A_SMALL_NETWORK_HASH.to_le_bytes());
        // A KingFreeA header of this rule is accepted up to the (missing) body.
        let error = NnueModel::from_bytes(&bytes).unwrap_err().to_string();
        assert!(!error.contains("NNUE_UNSUPPORTED_RULESET"), "{error}");
    }

    /// A 9x9 win-condition build reads its own KingFreeA header, and the header
    /// differs from every other plain rule's.
    #[cfg(not(any(feature = "small-board", feature = "heian")))]
    #[test]
    fn win_condition_builds_read_their_own_king_free_header() {
        assert_eq!(SQUARES, 81);
        assert_eq!(KING_FREE_BUILD_FEATURES, 1944 + UNMOVED_FEATURES);
        assert!(KING_FREE_BUILD_SUPPORTED);
        assert_ne!(PLAIN_RULE_ID, 0);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&KING_FREE_A_SMALL_NETWORK_HASH.to_le_bytes());
        let error = NnueModel::from_bytes(&bytes).unwrap_err().to_string();
        assert!(!error.contains("not supported"), "{error}");
        for other in [34u32, 35, 152, 53, 144, 172] {
            if other == PLAIN_RULE_ID {
                continue;
            }
            let tail = 0x534d_4231 ^ other.wrapping_mul(0x9e37_79b1) ^ (9 << 8 | 9);
            let hash = network_hash(composite_feature_set_hash(
                KING_FREE_A_FEATURE_SET_HASH,
                tail,
            ));
            assert_ne!(hash, KING_FREE_A_SMALL_NETWORK_HASH);
            assert_eq!(FeatureFamily::from_network_hash(hash), None);
        }
    }
}
