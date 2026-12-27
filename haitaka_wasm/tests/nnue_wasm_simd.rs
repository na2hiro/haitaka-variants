#![cfg(target_arch = "wasm32")]

use haitaka_wasm::nnue_kernels::{AffineKernel, clamp_accumulator, clipped_relu, dot_scalar};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
fn detected_wasm_kernel_matches_scalar() {
    let kernel = AffineKernel::detected();
    #[cfg(target_feature = "simd128")]
    assert_eq!(kernel.name(), "wasm-simd128");
    #[cfg(not(target_feature = "simd128"))]
    assert_eq!(kernel.name(), "scalar");

    for &len in &[0, 1, 15, 16, 17, 31, 32, 33, 1_024] {
        let input: Vec<u8> = (0..len)
            .map(|index| ((index * 37 + 11) & 255) as u8)
            .collect();
        let weights: Vec<i8> = (0..len)
            .map(|index| ((index * 29 + 7) & 255) as u8 as i8)
            .collect();
        assert_eq!(kernel.dot(&input, &weights), dot_scalar(&input, &weights));

        for &(value, weight) in &[(0, -128), (255, -128), (255, 127), (127, 127)] {
            let input = vec![value; len];
            let weights = vec![weight; len];
            assert_eq!(kernel.dot(&input, &weights), dot_scalar(&input, &weights));
        }
    }
}

/// The four-row clipped path at its extremes, and its fallbacks (values above
/// 127, lengths and row counts it does not take), all match scalar.
#[wasm_bindgen_test]
fn affine_layers_match_scalar() {
    let mut state = 0x9e37_79b9u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state >> 8
    };
    // The NNUE and SFNN layer shapes, then shapes the four-row path rejects.
    let shapes = [
        (256, 256, 16),
        (512, 512, 16),
        (1_024, 1_024, 16),
        (2_048, 2_048, 8),
        (4_096, 4_096, 8),
        (16, 32, 32),
        (16, 32, 64),
        (64, 64, 1),
        (512, 512, 15),
        (40, 64, 4),
    ];
    for (inputs, padded_inputs, outputs) in shapes {
        for max in [127u32, 255] {
            for trial in 0..6 {
                let input: Vec<u8> = (0..inputs)
                    .map(|_| {
                        if trial < 2 {
                            max as u8
                        } else {
                            (random() % (max + 1)) as u8
                        }
                    })
                    .collect();
                let weights: Vec<i8> = (0..padded_inputs * outputs)
                    .map(|_| match trial {
                        0 => -128,
                        1 => 127,
                        _ => random() as i8,
                    })
                    .collect();
                let biases: Vec<i32> = (0..outputs).map(|_| (random() << 8) as i32).collect();
                let mut scalar = vec![0; outputs];
                let mut detected = vec![0; outputs];
                AffineKernel::scalar().forward_into(
                    &input,
                    &weights,
                    &biases,
                    padded_inputs,
                    &mut scalar,
                );
                AffineKernel::detected().forward_into(
                    &input,
                    &weights,
                    &biases,
                    padded_inputs,
                    &mut detected,
                );
                assert_eq!(
                    detected, scalar,
                    "{inputs}x{outputs} max {max} trial {trial}"
                );
            }
        }
    }
}

/// Activations at the clamp bounds and beyond what the narrowing steps hold.
#[wasm_bindgen_test]
fn activations_match_their_definition() {
    let accumulator: Vec<i16> = (i16::MIN..=i16::MAX).collect();
    for len in [0, 1, 15, 16, 17, 256, accumulator.len()] {
        for part in [&accumulator[..len], &accumulator[accumulator.len() - len..]] {
            let mut output = vec![0; len];
            clamp_accumulator(part, &mut output);
            let expected: Vec<u8> = part.iter().map(|&v| v.clamp(0, 127) as u8).collect();
            assert_eq!(output, expected);
        }
    }

    let edges = [
        0,
        1,
        63,
        64,
        65,
        127 * 64,
        128 * 64,
        32_767 * 64,
        32_768 * 64,
        65_536 * 64,
    ];
    let values: Vec<i32> = edges
        .iter()
        .flat_map(|&v| [v - 1, v, v + 1, -v])
        .chain([i32::MIN, i32::MAX])
        .collect();
    for start in 0..values.len() {
        let input: [i32; 40] = std::array::from_fn(|i| values[(start + i) % values.len()]);
        let expected = input.map(|v| (v >> 6).clamp(0, 127) as u8);
        assert_eq!(clipped_relu::<6, 40>(&input), expected);
    }
}
