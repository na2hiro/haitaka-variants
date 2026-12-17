use super::*;
use haitaka::extended::classical::nnue::{FeatureLayout, Network, WIDTH};
use haitaka::extended::compiled::CompiledGame;
use haitaka::extended::compiled::Selected;

pub struct ClassicalNnue {
    layout: FeatureLayout<Selected>,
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
    pub const FORMAT: &str = "ClassicalPieceIds1-L1-256";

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

impl Network<Selected> for ClassicalNnue {
    type Accumulator = Accumulator;

    fn layout(&self) -> &FeatureLayout<Selected> {
        &self.layout
    }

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

    fn evaluate(&self, acc: &[Accumulator; 2], side: u8, bucket: usize) -> i32 {
        let mut transformed = [0; 2 * WIDTH];
        let (us, them) = (&acc[side as usize], &acc[(side ^ 1) as usize]);
        let (first, second) = transformed.split_at_mut(WIDTH);
        fill_transformed_features(first, &us.sums);
        fill_transformed_features(second, &them.sums);
        let psqt = (i64::from(us.psqt[bucket]) - i64::from(them.psqt[bucket])) / 2;
        let output = self.buckets[bucket].evaluate(&transformed);
        ((psqt + i64::from(output)) / i64::from(OUTPUT_SCALE)).clamp(-28_999, 28_999) as i32
    }
}
