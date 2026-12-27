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
        let transformer_hash = layout.feature_hash ^ (2 * WIDTH) as u32;
        let network_hash = transformer_hash ^ output_layer_hash_for_transformer_width(WIDTH);
        let mut reader = ByteReader::new(bytes);
        if reader.read_u32()? != VERSION || reader.read_u32()? != network_hash {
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
