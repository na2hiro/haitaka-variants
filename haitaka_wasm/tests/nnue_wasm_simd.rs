#![cfg(target_arch = "wasm32")]

use haitaka_wasm::nnue_kernels::{AffineKernel, dot_scalar};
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

/// Whole layers: extremes of the clipped path (activations up to 127), and
/// its fallbacks for larger values and odd shapes.
#[wasm_bindgen_test]
fn wasm_layers_match_scalar() {
    let kernel = AffineKernel::detected();
    for &(inputs, padded, outputs) in &[
        (512, 512, 16),
        (16, 32, 32),
        (32, 32, 1),
        (32, 32, 6),
        (24, 32, 4),
    ] {
        for max in [127, 255] {
            for trial in 0..4 {
                let input: Vec<u8> = (0..inputs)
                    .map(|i| {
                        if trial < 2 {
                            max
                        } else {
                            ((i * 37 + trial) % (max as usize + 1)) as u8
                        }
                    })
                    .collect();
                let weights: Vec<i8> = (0..padded * outputs)
                    .map(|i| match trial {
                        0 => -128,
                        1 => 127,
                        _ => ((i * 29 + 7 * trial) & 255) as u8 as i8,
                    })
                    .collect();
                let biases: Vec<i32> = (0..outputs).map(|i| i as i32 * 1_001 - 3).collect();
                let mut scalar = vec![0; outputs];
                let mut optimized = vec![0; outputs];
                AffineKernel::scalar().forward_into(&input, &weights, &biases, padded, &mut scalar);
                kernel.forward_into(&input, &weights, &biases, padded, &mut optimized);
                assert_eq!(optimized, scalar, "{inputs}x{outputs} max {max}");
            }
        }
    }
}
