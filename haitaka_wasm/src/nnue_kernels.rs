//! Integer affine kernels used by NNUE inference.
//!
//! The scalar implementation is the portability path and correctness oracle.
//! Optimized backends are selected once when an affine layer is loaded.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AffineKernel(AffineBackend);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AffineBackend {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "aarch64")]
    Neon,
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    WasmSimd128,
}

impl AffineKernel {
    pub const fn scalar() -> Self {
        Self(AffineBackend::Scalar)
    }

    pub fn detected() -> Self {
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        {
            Self(AffineBackend::WasmSimd128)
        }

        #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
        {
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("avx2") {
                return Self(AffineBackend::Avx2);
            }

            #[cfg(target_arch = "aarch64")]
            if std::arch::is_aarch64_feature_detected!("neon") {
                return Self(AffineBackend::Neon);
            }

            Self::scalar()
        }
    }

    pub const fn name(self) -> &'static str {
        match self.0 {
            AffineBackend::Scalar => "scalar",
            #[cfg(target_arch = "x86_64")]
            AffineBackend::Avx2 => "avx2",
            #[cfg(target_arch = "aarch64")]
            AffineBackend::Neon => "neon",
            #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
            AffineBackend::WasmSimd128 => "wasm-simd128",
        }
    }

    pub fn forward_into(
        self,
        input: &[u8],
        weights: &[i8],
        biases: &[i32],
        padded_input_dimensions: usize,
        output: &mut [i32],
    ) {
        debug_assert_eq!(biases.len(), output.len());
        debug_assert!(input.len() <= padded_input_dimensions);
        debug_assert!(weights.len() >= output.len() * padded_input_dimensions);

        #[cfg(target_arch = "x86_64")]
        if self.0 == AffineBackend::Avx2
            // `Avx2` is only returned after runtime feature detection.
            && unsafe { forward_avx2_clipped(input, weights, biases, padded_input_dimensions, output) }
        {
            return;
        }

        #[cfg(target_arch = "aarch64")]
        if self.0 == AffineBackend::Neon
            && std::arch::is_aarch64_feature_detected!("dotprod")
            // Checked just above; `Neon` itself follows runtime detection.
            && unsafe { forward_neon_dotprod_clipped(input, weights, biases, padded_input_dimensions, output) }
        {
            return;
        }

        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        if self.0 == AffineBackend::WasmSimd128
            // This variant only exists in binaries compiled with simd128.
            && unsafe { forward_wasm_simd128_clipped(input, weights, biases, padded_input_dimensions, output) }
        {
            return;
        }

        for (row, (bias, out)) in biases.iter().zip(output).enumerate() {
            let offset = row * padded_input_dimensions;
            let row_weights = &weights[offset..offset + input.len()];
            *out = bias.wrapping_add(self.dot(input, row_weights));
        }
    }

    pub fn forward_single(self, input: &[u8], weights: &[i8], bias: i32) -> i32 {
        let mut output = [0];
        self.forward_into(input, weights, &[bias], input.len(), &mut output);
        output[0]
    }

    pub fn dot(self, input: &[u8], weights: &[i8]) -> i32 {
        debug_assert_eq!(input.len(), weights.len());
        match self.0 {
            AffineBackend::Scalar => dot_scalar(input, weights),
            #[cfg(target_arch = "x86_64")]
            AffineBackend::Avx2 => {
                // `Avx2` is only returned after runtime feature detection. Tests
                // that force it also guard with the same detection macro.
                unsafe { dot_avx2(input, weights) }
            }
            #[cfg(target_arch = "aarch64")]
            AffineBackend::Neon => {
                // AArch64 feature detection above establishes this precondition.
                unsafe { dot_neon(input, weights) }
            }
            #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
            AffineBackend::WasmSimd128 => {
                // This variant only exists in binaries compiled with simd128.
                unsafe { dot_wasm_simd128(input, weights) }
            }
        }
    }
}

/// Each accumulator value clamped to 0..=127.
pub fn clamp_accumulator(accumulator: &[i16], output: &mut [u8]) {
    assert_eq!(accumulator.len(), output.len());
    #[allow(unused_mut)]
    let mut done = 0;
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        while done + 16 <= output.len() {
            // Both slices hold 16 more values; v128 accesses may be unaligned.
            unsafe {
                let source = accumulator.as_ptr().add(done).cast::<v128>();
                let bytes = i8x16_narrow_i16x8(v128_load(source), v128_load(source.add(1)));
                v128_store(
                    output.as_mut_ptr().add(done).cast(),
                    i8x16_max(bytes, i8x16_splat(0)),
                );
            }
            done += 16;
        }
    }
    for (out, &value) in output[done..].iter_mut().zip(&accumulator[done..]) {
        *out = value.clamp(0, 127) as u8;
    }
}

/// Each affine output shifted down by `SHIFT` and clamped to 0..=127.
pub fn clipped_relu<const SHIFT: u32, const N: usize>(input: &[i32; N]) -> [u8; N] {
    let mut output = [0; N];
    #[allow(unused_mut)]
    let mut done = 0;
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use std::arch::wasm32::*;
        while done + 16 <= N {
            // Both arrays hold 16 more values; v128 accesses may be unaligned.
            // The narrowing steps saturate, so they do not change the clamp.
            unsafe {
                let source = input.as_ptr().add(done).cast::<v128>();
                let shifted = |k| i32x4_shr(v128_load(source.add(k)), SHIFT);
                let low = i16x8_narrow_i32x4(shifted(0), shifted(1));
                let high = i16x8_narrow_i32x4(shifted(2), shifted(3));
                v128_store(
                    output.as_mut_ptr().add(done).cast(),
                    i8x16_max(i8x16_narrow_i16x8(low, high), i8x16_splat(0)),
                );
            }
            done += 16;
        }
    }
    for (out, &value) in output[done..].iter_mut().zip(&input[done..]) {
        *out = (value >> SHIFT).clamp(0, 127) as u8;
    }
    output
}

pub fn dot_scalar(input: &[u8], weights: &[i8]) -> i32 {
    input
        .iter()
        .zip(weights)
        .fold(0i32, |sum, (&value, &weight)| {
            sum.wrapping_add(i32::from(value) * i32::from(weight))
        })
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_avx2(input: &[u8], weights: &[i8]) -> i32 {
    use std::arch::x86_64::*;

    unsafe {
        let mut offset = 0;
        let mut sums = _mm256_setzero_si256();
        let ones = _mm256_set1_epi16(1);

        // Widen before multiplying. This is exact for the full u8/i8 domain;
        // unlike maddubs, it cannot saturate an intermediate i16 pair sum.
        while offset + 16 <= input.len() {
            let values = _mm_loadu_si128(input.as_ptr().add(offset).cast::<__m128i>());
            let row_weights = _mm_loadu_si128(weights.as_ptr().add(offset).cast::<__m128i>());
            let values = _mm256_cvtepu8_epi16(values);
            let row_weights = _mm256_cvtepi8_epi16(row_weights);
            let products = _mm256_mullo_epi16(values, row_weights);
            sums = _mm256_add_epi32(sums, _mm256_madd_epi16(products, ones));
            offset += 16;
        }

        let mut lanes = [0i32; 8];
        _mm256_storeu_si256(lanes.as_mut_ptr().cast::<__m256i>(), sums);
        let mut sum = lanes.into_iter().fold(0i32, i32::wrapping_add);
        for index in offset..input.len() {
            sum = sum.wrapping_add(i32::from(input[index]) * i32::from(weights[index]));
        }
        sum
    }
}

/// `forward_into` for activations in 0..=127, four rows at a time with
/// `maddubs`: a pair of u8 <= 127 times i8 products is within i16, so the
/// result is exact. Returns false, writing nothing, when the input has a
/// value above 127 or the shape does not fit; callers then take `dot`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn forward_avx2_clipped(
    input: &[u8],
    weights: &[i8],
    biases: &[i32],
    padded_input_dimensions: usize,
    output: &mut [i32],
) -> bool {
    use std::arch::x86_64::*;

    let len = input.len();
    if len == 0 || len % 16 != 0 || output.len() % 4 != 0 {
        return false;
    }
    let whole = len - len % 32;
    unsafe {
        // The last 16 bytes of an odd length, in a register of their own.
        let tail = if whole < len {
            _mm256_zextsi128_si256(_mm_loadu_si128(input.as_ptr().add(whole).cast::<__m128i>()))
        } else {
            _mm256_setzero_si256()
        };
        let mut high = tail;
        for offset in (0..whole).step_by(32) {
            high = _mm256_or_si256(
                high,
                _mm256_loadu_si256(input.as_ptr().add(offset).cast::<__m256i>()),
            );
        }
        if _mm256_movemask_epi8(high) != 0 {
            return false;
        }
        let ones = _mm256_set1_epi16(1);
        for group in (0..output.len()).step_by(4) {
            let mut sums = [_mm256_setzero_si256(); 4];
            for offset in (0..whole).step_by(32) {
                let values = _mm256_loadu_si256(input.as_ptr().add(offset).cast::<__m256i>());
                for (k, sum) in sums.iter_mut().enumerate() {
                    let row = weights
                        .as_ptr()
                        .add((group + k) * padded_input_dimensions + offset);
                    let products =
                        _mm256_maddubs_epi16(values, _mm256_loadu_si256(row.cast::<__m256i>()));
                    *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(products, ones));
                }
            }
            if whole < len {
                for (k, sum) in sums.iter_mut().enumerate() {
                    let row = weights
                        .as_ptr()
                        .add((group + k) * padded_input_dimensions + whole);
                    let row = _mm256_zextsi128_si256(_mm_loadu_si128(row.cast::<__m128i>()));
                    let products = _mm256_maddubs_epi16(tail, row);
                    *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(products, ones));
                }
            }
            // Reduce the four 8-lane sums to one lane each.
            let pair01 = _mm256_hadd_epi32(sums[0], sums[1]);
            let pair23 = _mm256_hadd_epi32(sums[2], sums[3]);
            let quad = _mm256_hadd_epi32(pair01, pair23);
            let reduced = _mm_add_epi32(
                _mm256_castsi256_si128(quad),
                _mm256_extracti128_si256(quad, 1),
            );
            let mut lanes = [0i32; 4];
            _mm_storeu_si128(lanes.as_mut_ptr().cast::<__m128i>(), reduced);
            for k in 0..4 {
                output[group + k] = biases[group + k].wrapping_add(lanes[k]);
            }
        }
    }
    true
}

/// `forward_into` for activations in 0..=127, four rows at a time with the
/// signed dot-product instruction: values below 128 read the same as i8, and
/// `sdot` accumulates in i32, so the result is exact. Returns false, writing
/// nothing, when the input has a value above 127 or the shape does not fit.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn forward_neon_dotprod_clipped(
    input: &[u8],
    weights: &[i8],
    biases: &[i32],
    padded_input_dimensions: usize,
    output: &mut [i32],
) -> bool {
    use std::arch::aarch64::*;

    let len = input.len();
    if len == 0 || len % 16 != 0 || output.len() % 4 != 0 {
        return false;
    }
    unsafe {
        let mut high = vdupq_n_u8(0);
        for offset in (0..len).step_by(16) {
            high = vmaxq_u8(high, vld1q_u8(input.as_ptr().add(offset)));
        }
        if vmaxvq_u8(high) > 127 {
            return false;
        }
        let values = input.as_ptr().cast::<i8>();
        for group in (0..output.len()).step_by(4) {
            let rows =
                [0, 1, 2, 3].map(|k| weights.as_ptr().add((group + k) * padded_input_dimensions));
            let mut sums = [vdupq_n_s32(0); 4];
            for offset in (0..len).step_by(16) {
                let x = vld1q_s8(values.add(offset));
                for k in 0..4 {
                    sums[k] = vdotq_s32(sums[k], x, vld1q_s8(rows[k].add(offset)));
                }
            }
            for k in 0..4 {
                output[group + k] = biases[group + k].wrapping_add(vaddvq_s32(sums[k]));
            }
        }
    }
    true
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_neon(input: &[u8], weights: &[i8]) -> i32 {
    use std::arch::aarch64::*;

    unsafe {
        let mut offset = 0;
        let mut sums = vdupq_n_s32(0);
        while offset + 16 <= input.len() {
            let values = vld1q_u8(input.as_ptr().add(offset));
            let row_weights = vld1q_s8(weights.as_ptr().add(offset));

            let values_low = vreinterpretq_s16_u16(vmovl_u8(vget_low_u8(values)));
            let values_high = vreinterpretq_s16_u16(vmovl_high_u8(values));
            let weights_low = vmovl_s8(vget_low_s8(row_weights));
            let weights_high = vmovl_high_s8(row_weights);
            sums = vaddq_s32(sums, vpaddlq_s16(vmulq_s16(values_low, weights_low)));
            sums = vaddq_s32(sums, vpaddlq_s16(vmulq_s16(values_high, weights_high)));
            offset += 16;
        }

        let mut sum = vaddvq_s32(sums);
        for index in offset..input.len() {
            sum = sum.wrapping_add(i32::from(input[index]) * i32::from(weights[index]));
        }
        sum
    }
}

/// `forward_into` for activations in 0..=127, four rows at a time: values below
/// 128 read the same as i8, and the sum of two products (at most 2 * 127 * 128)
/// fits i16, so both halves share one widening add and the result is exact.
/// Returns false, writing nothing, when the input has a value above 127 or the
/// shape does not fit.
///
/// `extmul` is what ARM engines turn into `smull`/`sadalp`. A version built on
/// `i32x4_dot_i16x8` is about 5% faster in search on x86 but about 20% slower on ARM.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[target_feature(enable = "simd128")]
unsafe fn forward_wasm_simd128_clipped(
    input: &[u8],
    weights: &[i8],
    biases: &[i32],
    padded_input_dimensions: usize,
    output: &mut [i32],
) -> bool {
    use std::arch::wasm32::*;

    let len = input.len();
    if len == 0 || len % 16 != 0 {
        return false;
    }
    unsafe {
        let mut high = i8x16_splat(0);
        for offset in (0..len).step_by(16) {
            high = v128_or(high, v128_load(input.as_ptr().add(offset).cast::<v128>()));
        }
        if i8x16_bitmask(high) != 0 {
            return false;
        }
        let mut row = 0;
        while row + 4 <= output.len() {
            wasm_simd128_rows::<4>(input, weights, biases, padded_input_dimensions, row, output);
            row += 4;
        }
        while row < output.len() {
            wasm_simd128_rows::<1>(input, weights, biases, padded_input_dimensions, row, output);
            row += 1;
        }
    }
    true
}

/// `N` rows from `first` of [`forward_wasm_simd128_clipped`], under its conditions.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[target_feature(enable = "simd128")]
#[inline]
unsafe fn wasm_simd128_rows<const N: usize>(
    input: &[u8],
    weights: &[i8],
    biases: &[i32],
    padded_input_dimensions: usize,
    first: usize,
    output: &mut [i32],
) {
    use std::arch::wasm32::*;

    unsafe {
        let rows: [*const i8; N] =
            std::array::from_fn(|k| weights.as_ptr().add((first + k) * padded_input_dimensions));
        let mut sums = [i32x4_splat(0); N];
        for offset in (0..input.len()).step_by(16) {
            let values = v128_load(input.as_ptr().add(offset).cast::<v128>());
            for k in 0..N {
                let row = v128_load(rows[k].add(offset).cast::<v128>());
                let products = i16x8_add(
                    i16x8_extmul_low_i8x16(values, row),
                    i16x8_extmul_high_i8x16(values, row),
                );
                sums[k] = i32x4_add(sums[k], i32x4_extadd_pairwise_i16x8(products));
            }
        }
        for k in 0..N {
            output[first + k] = biases[first + k]
                .wrapping_add(i32x4_extract_lane::<0>(sums[k]))
                .wrapping_add(i32x4_extract_lane::<1>(sums[k]))
                .wrapping_add(i32x4_extract_lane::<2>(sums[k]))
                .wrapping_add(i32x4_extract_lane::<3>(sums[k]));
        }
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[target_feature(enable = "simd128")]
unsafe fn dot_wasm_simd128(input: &[u8], weights: &[i8]) -> i32 {
    use std::arch::wasm32::*;

    unsafe {
        let mut offset = 0;
        let mut sums = i32x4_splat(0);
        while offset + 16 <= input.len() {
            let values = v128_load(input.as_ptr().add(offset).cast::<v128>());
            let row_weights = v128_load(weights.as_ptr().add(offset).cast::<v128>());

            let values_low = u16x8_extend_low_u8x16(values);
            let values_high = u16x8_extend_high_u8x16(values);
            let weights_low = i16x8_extend_low_i8x16(row_weights);
            let weights_high = i16x8_extend_high_i8x16(row_weights);
            sums = i32x4_add(
                sums,
                i32x4_extadd_pairwise_i16x8(i16x8_mul(values_low, weights_low)),
            );
            sums = i32x4_add(
                sums,
                i32x4_extadd_pairwise_i16x8(i16x8_mul(values_high, weights_high)),
            );
            offset += 16;
        }

        let mut sum = i32x4_extract_lane::<0>(sums)
            .wrapping_add(i32x4_extract_lane::<1>(sums))
            .wrapping_add(i32x4_extract_lane::<2>(sums))
            .wrapping_add(i32x4_extract_lane::<3>(sums));
        for index in offset..input.len() {
            sum = sum.wrapping_add(i32::from(input[index]) * i32::from(weights[index]));
        }
        sum
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    fn available_optimized_kernel() -> Option<AffineKernel> {
        let detected = AffineKernel::detected();
        (detected != AffineKernel::scalar()).then_some(detected)
    }

    #[test]
    fn detected_kernel_matches_scalar_for_random_and_boundary_inputs() {
        let Some(kernel) = available_optimized_kernel() else {
            return;
        };
        let mut rng = StdRng::seed_from_u64(0x5eed_600d);

        for &len in &[0, 1, 15, 16, 17, 31, 32, 33, 1_024] {
            for _ in 0..64 {
                let input: Vec<u8> = (0..len).map(|_| rng.random()).collect();
                let weights: Vec<i8> = (0..len).map(|_| rng.random()).collect();
                assert_eq!(
                    kernel.dot(&input, &weights),
                    dot_scalar(&input, &weights),
                    "{} kernel, input length {len}",
                    kernel.name()
                );
            }

            for &(value, weight) in &[(0, -128), (255, -128), (255, 127), (127, 127)] {
                let input = vec![value; len];
                let weights = vec![weight; len];
                assert_eq!(kernel.dot(&input, &weights), dot_scalar(&input, &weights));
            }
        }
    }

    #[test]
    fn affine_rows_and_padding_match_scalar() {
        let Some(kernel) = available_optimized_kernel() else {
            return;
        };
        let mut rng = StdRng::seed_from_u64(0x00a6_614e);

        for &(inputs, padded_inputs, outputs) in &[(1_024, 1_024, 16), (16, 32, 32), (32, 32, 1)] {
            let input: Vec<u8> = (0..inputs).map(|_| rng.random_range(0..=127)).collect();
            let weights: Vec<i8> = (0..padded_inputs * outputs).map(|_| rng.random()).collect();
            let biases: Vec<i32> = (0..outputs)
                .map(|_| rng.random_range(-1_000_000..=1_000_000))
                .collect();
            let mut scalar = vec![0; outputs];
            let mut optimized = vec![0; outputs];
            AffineKernel::scalar().forward_into(
                &input,
                &weights,
                &biases,
                padded_inputs,
                &mut scalar,
            );
            kernel.forward_into(&input, &weights, &biases, padded_inputs, &mut optimized);
            assert_eq!(optimized, scalar, "{} kernel", kernel.name());
        }
    }

    /// The four-row clipped path, its extremes, and its fallbacks (values above
    /// 127, lengths and row counts it does not take) all match scalar.
    #[test]
    fn clipped_affine_extremes_and_fallbacks_match_scalar() {
        let Some(kernel) = available_optimized_kernel() else {
            return;
        };
        let mut rng = StdRng::seed_from_u64(0x0c11_9ed0);
        let shapes = [
            (512, 512, 16),
            (32, 32, 32),
            (64, 96, 8),
            (512, 512, 15),
            (48, 64, 4),
        ];
        for &(inputs, padded_inputs, outputs) in &shapes {
            for max in [127u8, 255] {
                for trial in 0..8 {
                    let input: Vec<u8> = match trial {
                        0 => vec![max; inputs],
                        _ => (0..inputs).map(|_| rng.random_range(0..=max)).collect(),
                    };
                    let weights: Vec<i8> = match trial {
                        0 => vec![-128; padded_inputs * outputs],
                        1 => vec![127; padded_inputs * outputs],
                        _ => (0..padded_inputs * outputs).map(|_| rng.random()).collect(),
                    };
                    let biases: Vec<i32> = (0..outputs).map(|_| rng.random()).collect();
                    let mut scalar = vec![0; outputs];
                    let mut optimized = vec![0; outputs];
                    AffineKernel::scalar().forward_into(
                        &input,
                        &weights,
                        &biases,
                        padded_inputs,
                        &mut scalar,
                    );
                    kernel.forward_into(&input, &weights, &biases, padded_inputs, &mut optimized);
                    assert_eq!(
                        optimized,
                        scalar,
                        "{} {inputs}x{outputs} max {max}",
                        kernel.name()
                    );
                }
            }
        }
    }
}
