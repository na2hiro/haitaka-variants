use super::*;
#[cfg(not(feature = "four-player"))]
use haitaka::extended::classical::nnue::{FeatureLayout, Network, WIDTH};
use haitaka::extended::compiled::CompiledGame;
#[cfg(not(feature = "four-player"))]
use haitaka::extended::compiled::Selected;
#[cfg(feature = "four-player")]
use haitaka::extended::four_player::nnue::{FeatureLayout, Network, WIDTH};

pub struct ClassicalNnue {
    #[cfg(not(feature = "four-player"))]
    layout: FeatureLayout<Selected>,
    #[cfg(feature = "four-player")]
    layout: FeatureLayout,
    transformer: FeatureTransformer,
    buckets: Vec<BucketNetwork>,
    description: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Accumulator {
    sums: [i16; WIDTH],
    psqt: [i32; PSQT_BUCKETS],
}

impl ClassicalNnue {
    #[cfg(not(feature = "four-player"))]
    pub const FORMAT: &str = if WIDTH == 128 {
        "ClassicalPieceIds1-L1-128"
    } else {
        "ClassicalPieceIds1-L1-256"
    };
    #[cfg(feature = "four-player")]
    pub const FORMAT: &str = "FourPlayerPieceIds1-L1-256";

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NnueError> {
        let layout = FeatureLayout::new().map_err(NnueError::new)?;
        let mut reader = ByteReader::new(bytes);
        let (version, hash) = (reader.read_u32()?, reader.read_u32()?);
        let hashes = |feature_hash: u32| {
            let transformer = feature_hash ^ (2 * WIDTH) as u32;
            let network = transformer ^ output_layer_hash_for_transformer_width(WIDTH);
            (transformer, network)
        };
        #[cfg(feature = "minishogi-3d")]
        let layout = if hash == hashes(layout.feature_hash).1 {
            layout
        } else {
            FeatureLayout::with_king_zones().map_err(NnueError::new)?
        };
        let (transformer_hash, network_hash) = hashes(layout.feature_hash);
        if version != VERSION || hash != network_hash {
            return Err(NnueError::new(
                "incompatible classical NNUE version, rule layout or L1 width",
            ));
        }
        let description_length = reader.read_u32()? as usize;
        let description = reader.read_string(description_length)?;
        reader.read_section_header(transformer_hash)?;
        let transformer = FeatureTransformer::read(&mut reader, WIDTH, layout.material.len())?;
        let buckets = BucketNetwork::read_stacks(&mut reader, WIDTH)?;
        reader.ensure_finished()?;
        #[cfg(feature = "four-player")]
        let buckets = if haitaka::extended::four_player::TEAMS {
            buckets
        } else {
            let mut constant_input = [0; 2 * WIDTH];
            fill_transformed_features(&mut constant_input[WIDTH..], &transformer.biases);
            buckets
                .into_iter()
                .map(|mut bucket| {
                    // The second input is an empty feature bag in singles. Fold
                    // its constant transformer output into each first-layer bias.
                    let layer = &mut bucket.hidden1;
                    let mut biases = vec![0; layer.output_dimensions];
                    layer.forward_into(&constant_input, &mut biases);
                    layer.biases = biases;
                    layer.weights = layer
                        .weights
                        .chunks_exact(2 * WIDTH)
                        .flat_map(|row| row[..WIDTH].iter().copied())
                        .collect();
                    layer.padded_input_dimensions = WIDTH;
                    bucket
                })
                .collect()
        };
        Ok(Self {
            layout,
            transformer,
            buckets,
            description,
        })
    }

    /// The text stored at export, which Shogitter checks against its model manifest.
    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn search_json(
        &self,
        position: &str,
        depth: u8,
        timeout_ms: u32,
        node_budget: u32,
    ) -> Result<String, String> {
        let result = CompiledGame::parse(position)?.search_with_nnue(
            depth,
            timeout_ms,
            node_budget,
            self,
        )?;
        result.to_json()
    }
}

impl ClassicalNnue {
    fn empty(&self) -> Accumulator {
        let mut sums = [0; WIDTH];
        sums.copy_from_slice(&self.transformer.biases);
        Accumulator {
            sums,
            psqt: [0; PSQT_BUCKETS],
        }
    }

    fn update(&self, acc: &mut Accumulator, row: u16, add: bool) {
        let (weights, psqt) = (&self.transformer.weights, &self.transformer.psqt_weights);
        let row = usize::from(row);
        let weights = &weights[row * WIDTH..][..WIDTH];
        let psqt = &psqt[row * PSQT_BUCKETS..][..PSQT_BUCKETS];
        // Modular accumulation is order-independent, including for files with
        // out-of-range weights. Normal exports fit the signed accumulator.
        if add {
            for (sum, &weight) in acc.sums.iter_mut().zip(weights) {
                *sum = sum.wrapping_add(weight);
            }
            for (sum, &weight) in acc.psqt.iter_mut().zip(psqt) {
                *sum = sum.wrapping_add(weight);
            }
        } else {
            for (sum, &weight) in acc.sums.iter_mut().zip(weights) {
                *sum = sum.wrapping_sub(weight);
            }
            for (sum, &weight) in acc.psqt.iter_mut().zip(psqt) {
                *sum = sum.wrapping_sub(weight);
            }
        }
    }

    fn evaluate_pair(&self, us: &Accumulator, them: Option<&Accumulator>, bucket: usize) -> i32 {
        let mut transformed = [0; 2 * WIDTH];
        let (first, second) = transformed.split_at_mut(WIDTH);
        fill_transformed_features(first, &us.sums);
        if let Some(them) = them {
            fill_transformed_features(second, &them.sums);
        }
        let other_psqt = them.map_or(0, |acc| acc.psqt[bucket]);
        let psqt = (i64::from(us.psqt[bucket]) - i64::from(other_psqt)) / 2;
        let bucket_net = &self.buckets[bucket];
        let output =
            bucket_net.evaluate(&transformed[..bucket_net.hidden1.padded_input_dimensions]);
        ((psqt + i64::from(output)) / i64::from(OUTPUT_SCALE)).clamp(-28_999, 28_999) as i32
    }
}

type Weights = [i16; WIDTH];

impl ClassicalNnue {
    #[inline]
    fn weights(&self) -> &[Weights] {
        self.transformer.weights.as_chunks::<WIDTH>().0
    }

    #[inline]
    fn psqt_after(&self, mut psqt: i32, [removed, added]: [&[u16]; 2], bucket: usize) -> i32 {
        let weights = &self.transformer.psqt_weights;
        for &row in added {
            psqt = psqt.wrapping_add(weights[usize::from(row) * PSQT_BUCKETS + bucket]);
        }
        for &row in removed {
            psqt = psqt.wrapping_sub(weights[usize::from(row) * PSQT_BUCKETS + bucket]);
        }
        psqt
    }
}

/// Call `$body` compiled for AVX2 where the processor has it.
macro_rules! with_avx2 {
    ($name:ident, $body:ident, $out:ty) => {
        #[inline]
        fn $name(out: &mut $out, base: &Weights, table: &[Weights], rows: [&[u16]; 2]) {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn fast(out: &mut $out, base: &Weights, table: &[Weights], rows: [&[u16]; 2]) {
                    $body(out, base, table, rows)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // The feature was just detected.
                    return unsafe { fast(out, base, table, rows) };
                }
            }
            $body(out, base, table, rows)
        }
    };
}
with_avx2!(add_rows, add_rows_body, Weights);
with_avx2!(transform_rows, transform_rows_body, [u8; WIDTH]);

/// Lanes summed over all rows before the next ones: a few vector registers.
const LANES: usize = 32;

// Plain index loops: these vectorize at any inlining depth, iterator chains
// inside a `target_feature` function do not.
#[inline(always)]
fn sum_lanes(base: &Weights, table: &[Weights], rows: [&[u16]; 2], at: usize) -> [i16; LANES] {
    let lanes = |row: &Weights| -> [i16; LANES] { row[at..at + LANES].try_into().unwrap() };
    let mut sums = lanes(base);
    let [removed, added] = rows;
    for &row in added {
        let row = lanes(&table[usize::from(row)]);
        for i in 0..LANES {
            sums[i] = sums[i].wrapping_add(row[i]);
        }
    }
    for &row in removed {
        let row = lanes(&table[usize::from(row)]);
        for i in 0..LANES {
            sums[i] = sums[i].wrapping_sub(row[i]);
        }
    }
    sums
}

#[inline(always)]
fn add_rows_body(out: &mut Weights, base: &Weights, table: &[Weights], rows: [&[u16]; 2]) {
    for at in (0..WIDTH).step_by(LANES) {
        out[at..at + LANES].copy_from_slice(&sum_lanes(base, table, rows, at));
    }
}

/// `fill_transformed_features` of `base` after the change.
#[inline(always)]
fn transform_rows_body(
    out: &mut [u8; WIDTH],
    base: &Weights,
    table: &[Weights],
    rows: [&[u16]; 2],
) {
    for at in (0..WIDTH).step_by(LANES) {
        let sums = sum_lanes(base, table, rows, at);
        let mut bytes = [0u8; LANES];
        for i in 0..LANES {
            bytes[i] = sums[i].clamp(0, 127) as u8;
        }
        out[at..at + LANES].copy_from_slice(&bytes);
    }
}

#[cfg(not(feature = "four-player"))]
impl Network<Selected> for ClassicalNnue {
    type Accumulator = Accumulator;
    fn layout(&self) -> &FeatureLayout<Selected> {
        &self.layout
    }
    fn empty(&self) -> Accumulator {
        self.empty()
    }
    fn update(&self, acc: &mut Accumulator, row: u16, add: bool) {
        self.update(acc, row, add);
    }
    fn evaluate(&self, acc: &[Accumulator; 2], side: u8, bucket: usize) -> i32 {
        self.evaluate_pair(&acc[side as usize], Some(&acc[(side ^ 1) as usize]), bucket)
    }
    fn changed(&self, acc: &[Accumulator; 2], rows: [[&[u16]; 2]; 2]) -> [Accumulator; 2] {
        let mut next = *acc;
        for ((next, acc), rows) in next.iter_mut().zip(acc).zip(rows) {
            add_rows(&mut next.sums, &acc.sums, self.weights(), rows);
            for (bucket, psqt) in next.psqt.iter_mut().enumerate() {
                *psqt = self.psqt_after(*psqt, rows, bucket);
            }
        }
        next
    }

    fn evaluate_changed(
        &self,
        acc: &[Accumulator; 2],
        rows: [[&[u16]; 2]; 2],
        side: u8,
        bucket: usize,
    ) -> i32 {
        let mut transformed = [0; 2 * WIDTH];
        let mut psqt = [0; 2];
        for (i, out) in transformed
            .as_chunks_mut::<WIDTH>()
            .0
            .iter_mut()
            .enumerate()
        {
            let perspective = usize::from(side) ^ i;
            let (acc, rows) = (&acc[perspective], rows[perspective]);
            transform_rows(out, &acc.sums, self.weights(), rows);
            psqt[i] = self.psqt_after(acc.psqt[bucket], rows, bucket);
        }
        let psqt = (i64::from(psqt[0]) - i64::from(psqt[1])) / 2;
        let output = self.buckets[bucket].evaluate(&transformed);
        ((psqt + i64::from(output)) / i64::from(OUTPUT_SCALE)).clamp(-28_999, 28_999) as i32
    }
}

#[cfg(feature = "four-player")]
impl Network for ClassicalNnue {
    type Accumulator = Accumulator;
    fn layout(&self) -> &FeatureLayout {
        &self.layout
    }
    fn empty(&self) -> Accumulator {
        self.empty()
    }
    fn update(&self, acc: &mut Accumulator, row: u16, add: bool) {
        self.update(acc, row, add);
    }
    fn evaluate(&self, us: &Accumulator, them: Option<&Accumulator>, bucket: usize) -> i32 {
        self.evaluate_pair(us, them, bucket)
    }
}
