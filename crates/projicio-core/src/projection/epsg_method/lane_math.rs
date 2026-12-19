// adapted from rust-lang/libm's k_sin.rs, k_cos.rs, rem_pio2.rs, atan.rs, atan2.rs, exp.rs, expm1.rs, log.rs, log1p.rs, sinh.rs, atanh.rs and asinh.rs (MIT), ports of FreeBSD msun, Copyright (C) 1993 by Sun Microsystems, Inc., freely granted provided this notice is preserved, see LICENSES/libm-MIT.txt

use std::f64::consts::{FRAC_2_PI, FRAC_PI_2, FRAC_PI_4, LN_2, LOG2_E, PI};

use fearless_simd::{Simd, f64x4, prelude::*};

// rem_pio2.rs splits pi/2 into PIO2_1, whose small whole multiples are exact, and the rest PIO2_1T
const PIO2_1: f64 = 1.5707963267341256;
const PIO2_1T: f64 = 6.077100506506192e-11;

const S1: f64 = -0.16666666666666632;
const S2: f64 = 0.00833333333332249;
const S3: f64 = -0.0001984126982985795;
const S4: f64 = 2.7557313707070068e-06;
const S5: f64 = -2.5050760253406863e-08;
const S6: f64 = 1.58969099521155e-10;

const C1: f64 = 0.0416666666666666;
const C2: f64 = -0.001388888888887411;
const C3: f64 = 2.480158728947673e-05;
const C4: f64 = -2.7557314351390663e-07;
const C5: f64 = 2.087572321298175e-09;
const C6: f64 = -1.1359647557788195e-11;

#[inline(always)]
fn kernel_sin<S: Simd>(x: f64x4<S>, tail: f64x4<S>) -> f64x4<S> {
    let z = x * x;
    let w = z * z;
    let r = S2 + z * (S3 + z * S4) + z * w * (S5 + z * S6);
    let v = z * x;
    x - ((z * (tail * 0.5 - v * r) - tail) - v * S1)
}

#[inline(always)]
fn kernel_cos<S: Simd>(x: f64x4<S>, tail: f64x4<S>) -> f64x4<S> {
    let z = x * x;
    let w = z * z;
    let r = z * (C1 + z * (C2 + z * C3)) + w * w * (C4 + z * (C5 + z * C6));
    let half_z = z * 0.5;
    let w = 1.0 - half_z;
    w + (((1.0 - w) - half_z) + (z * r - x * tail))
}

// rem_pio2.rs's first round, which sin_cos runs alone, is good to 85 bits away from multiples of pi/2 for angles below this
pub(super) const SIN_COS_ARGUMENT_LIMIT: f64 = 16.0;

#[inline(always)]
pub(super) fn sin_cos<S: Simd>(x: f64x4<S>) -> (f64x4<S>, f64x4<S>) {
    let quadrant = (x * FRAC_2_PI).round_ties_even();
    let reduced = x - quadrant * PIO2_1;
    let tail_part = quadrant * PIO2_1T;
    let head = reduced - tail_part;
    let tail = (reduced - head) - tail_part;
    let sin = kernel_sin(head, tail);
    let cos = kernel_cos(head, tail);
    let quadrant = quadrant - (quadrant * 0.25).floor() * 4.0;
    let first = quadrant.simd_eq(1.0);
    let second = quadrant.simd_eq(2.0);
    let third = quadrant.simd_eq(3.0);
    let swapped = first | third;
    let sin_of_quadrant = swapped.select(cos, sin);
    let cos_of_quadrant = swapped.select(sin, cos);
    (
        (second | third).select(-sin_of_quadrant, sin_of_quadrant),
        (first | second).select(-cos_of_quadrant, cos_of_quadrant),
    )
}

const ATAN_HI: [f64; 4] = [0.4636476090008061, FRAC_PI_4, 0.982793723247329, FRAC_PI_2];
const ATAN_LO: [f64; 4] = [
    2.2698777452961687e-17,
    3.061616997868383e-17,
    1.3903311031230998e-17,
    6.123233995736766e-17,
];
const AT: [f64; 11] = [
    0.3333333333333293,
    -0.19999999999876483,
    0.14285714272503466,
    -0.11111110405462356,
    0.09090887133436507,
    -0.0769187620504483,
    0.06661073137387531,
    -0.058335701337905735,
    0.049768779946159324,
    -0.036531572744216916,
    0.016285820115365782,
];

#[inline(always)]
fn atan_of_non_negative<S: Simd>(simd: S, t: f64x4<S>) -> f64x4<S> {
    // atan.rs picks one of five intervals by t, each reduced around atan(0), atan(0.5), atan(1), atan(1.5) or atan(inf)
    let zero = f64x4::splat(simd, 0.0);
    let one = f64x4::splat(simd, 1.0);
    let above_7_16 = t.simd_ge(7.0 / 16.0);
    let above_11_16 = t.simd_ge(11.0 / 16.0);
    let above_19_16 = t.simd_ge(19.0 / 16.0);
    let above_39_16 = t.simd_ge(39.0 / 16.0);
    let numerator = above_39_16.select(
        -one,
        above_19_16.select(
            t - 1.5,
            above_11_16.select(t - 1.0, above_7_16.select(t * 2.0 - 1.0, t)),
        ),
    );
    let denominator = above_39_16.select(
        t,
        above_19_16.select(
            t * 1.5 + 1.0,
            above_11_16.select(t + 1.0, above_7_16.select(t + 2.0, one)),
        ),
    );
    let table = |values: [f64; 4]| {
        above_39_16.select(
            f64x4::splat(simd, values[3]),
            above_19_16.select(
                f64x4::splat(simd, values[2]),
                above_11_16.select(
                    f64x4::splat(simd, values[1]),
                    above_7_16.select(f64x4::splat(simd, values[0]), zero),
                ),
            ),
        )
    };
    let x = numerator / denominator;
    let z = x * x;
    let w = z * z;
    let odd = z * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let even = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    table(ATAN_HI) - ((x * (odd + even) - table(ATAN_LO)) - x)
}

const PI_LO: f64 = 1.2246467991473532e-16;

#[inline(always)]
pub(super) fn atan2<S: Simd>(simd: S, y: f64x4<S>, x: f64x4<S>) -> f64x4<S> {
    // atan2.rs returns a signed zero or pi for a zero y, which y / x leaves as 0/0 when x is zero too
    let ratio = y
        .simd_eq(0.0)
        .select(f64x4::splat(simd, 0.0), (y / x).abs());
    let z = atan_of_non_negative(simd, ratio);
    let angle = x.is_sign_negative().select(PI - (z - PI_LO), z);
    angle.copysign(y)
}

const LN2_HI: f64 = 0.6931471803691238;
const LN2_LO: f64 = 1.9082149292705877e-10;
const LG1: f64 = 0.6666666666666735;
const LG2: f64 = 0.3999999999940942;
const LG3: f64 = 0.2857142874366239;
const LG4: f64 = 0.22222198432149784;
const LG5: f64 = 0.1818357216161805;
const LG6: f64 = 0.15313837699209373;
const LG7: f64 = 0.14798198605116586;
// log1p.rs takes 1 + x as its own reduced argument below sqrt(2) - 1, the double with high word 0x3fda827a
const SQRT_2_MINUS_1: f64 = 0.41421353816986084;
const TWO_TO_52: f64 = 4_503_599_627_370_496.0;
const TWO_TO_MINUS_26: f64 = 1.0 / 67_108_864.0;
const TWO_TO_MINUS_32: f64 = 1.0 / 4_294_967_296.0;

struct ReducedLogarithmArgument<S: Simd> {
    exponent: f64x4<S>,
    mantissa_minus_one: f64x4<S>,
}

#[inline(always)]
fn reduced_logarithm_argument<S: Simd>(value: f64x4<S>) -> ReducedLogarithmArgument<S> {
    // log.rs and log1p.rs move the high word so that the exponent's mantissa lands between sqrt(2)/2 and sqrt(2)
    let shifted = value.to_bits() + ((0x3ff0_0000_u64 - 0x3fe6_a09e) << 32);
    let biased_exponent = shifted >> 52;
    ReducedLogarithmArgument {
        exponent: f64x4::from_bits(biased_exponent | TWO_TO_52.to_bits()) - (TWO_TO_52 + 1023.0),
        mantissa_minus_one: f64x4::from_bits(
            (shifted & 0x000f_ffff_ffff_ffff_u64) + (0x3fe6_a09e_u64 << 32),
        ) - 1.0,
    }
}

#[inline(always)]
fn logarithm_of_reduced<S: Simd>(
    f: f64x4<S>,
    exponent: f64x4<S>,
    correction: f64x4<S>,
) -> f64x4<S> {
    let half_f_squared = f * f * 0.5;
    let s = f / (f + 2.0);
    let z = s * s;
    let w = z * z;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    s * (half_f_squared + (t2 + t1)) + (exponent * LN2_LO + correction) - half_f_squared
        + f
        + exponent * LN2_HI
}

#[inline(always)]
pub(super) fn log<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let reduced = reduced_logarithm_argument(x);
    let logarithm = logarithm_of_reduced(
        reduced.mantissa_minus_one,
        reduced.exponent,
        f64x4::splat(simd, 0.0),
    );
    // log.rs scales subnormals up first and returns infinities for zero and infinity, which these lanes leave as NaN
    let positive_normal = x.simd_ge(f64::MIN_POSITIVE) & x.simd_lt(f64::INFINITY);
    positive_normal.select(logarithm, f64x4::splat(simd, f64::NAN))
}

#[inline(always)]
fn log1p_of_non_negative<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let zero = f64x4::splat(simd, 0.0);
    let one_plus_x = x + 1.0;
    let ReducedLogarithmArgument {
        exponent,
        mantissa_minus_one: mantissa,
    } = reduced_logarithm_argument(one_plus_x);
    // log1p.rs's correction for the rounding of 1 + x, which vanishes from exponent 54 on
    let correction = exponent
        .simd_ge(2.0)
        .select(1.0 - (one_plus_x - x), x - (one_plus_x - 1.0))
        / one_plus_x;
    let correction = exponent.simd_ge(54.0).select(zero, correction);
    let small = x.simd_lt(SQRT_2_MINUS_1);
    let f = small.select(x, mantissa);
    let correction = small.select(zero, correction);
    let exponent = small.select(zero, exponent);
    logarithm_of_reduced(f, exponent, correction)
}

#[inline(always)]
pub(super) fn atanh<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    // atanh.rs's two forms, which hold for |x| < 1
    let magnitude = x.abs();
    let argument = magnitude.simd_lt(0.5).select(
        magnitude * 2.0 + magnitude * 2.0 * magnitude / (1.0 - magnitude),
        magnitude / (1.0 - magnitude) * 2.0,
    );
    let value = log1p_of_non_negative(simd, argument) * 0.5;
    magnitude
        .simd_lt(TWO_TO_MINUS_32)
        .select(magnitude, value)
        .copysign(x)
}

const EXP_P1: f64 = 0.16666666666666602;
const EXP_P2: f64 = -0.0027777777777015593;
const EXP_P3: f64 = 6.613756321437934e-05;
const EXP_P4: f64 = -1.6533902205465252e-06;
const EXP_P5: f64 = 4.1381367970572385e-08;
// exp and expm1 are infinite or zero past this, and their 2^k still splits into two normal powers of two
const EXP_ARGUMENT_LIMIT: f64 = 1400.0;

#[inline(always)]
fn power_of_two<S: Simd>(k: f64x4<S>) -> f64x4<S> {
    // k + 2^52 + 1023 has k's biased exponent as its low mantissa bits, for whole k from -1022 to 1023
    f64x4::from_bits(((k + (TWO_TO_52 + 1023.0)).to_bits() & 0x000f_ffff_ffff_ffff_u64) << 52)
}

#[inline(always)]
fn scaled_by_power_of_two<S: Simd>(y: f64x4<S>, k: f64x4<S>) -> f64x4<S> {
    let first = (k * 0.5).floor();
    y * power_of_two(first) * power_of_two(k - first)
}

#[inline(always)]
fn limited_exponent_argument<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let limit = f64x4::splat(simd, EXP_ARGUMENT_LIMIT);
    let x = x.simd_gt(EXP_ARGUMENT_LIMIT).select(limit, x);
    x.simd_lt(-EXP_ARGUMENT_LIMIT).select(-limit, x)
}

#[inline(always)]
pub(super) fn exp<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let x = limited_exponent_argument(simd, x);
    let k = (x * LOG2_E).round_ties_even();
    let hi = x - k * LN2_HI;
    let lo = k * LN2_LO;
    let r = hi - lo;
    let r_squared = r * r;
    let c = r - r_squared
        * (EXP_P1
            + r_squared
                * (EXP_P2 + r_squared * (EXP_P3 + r_squared * (EXP_P4 + r_squared * EXP_P5))));
    scaled_by_power_of_two((r * c / (2.0 - c) - lo + hi) + 1.0, k)
}

const EXPM1_Q1: f64 = -0.03333333333333313;
const EXPM1_Q2: f64 = 0.0015873015872548146;
const EXPM1_Q3: f64 = -7.93650757867488e-05;
const EXPM1_Q4: f64 = 4.008217827329362e-06;
const EXPM1_Q5: f64 = -2.0109921818362437e-07;

#[inline(always)]
fn expm1<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let x = limited_exponent_argument(simd, x);
    let k = (x * LOG2_E).round_ties_even();
    let hi = x - k * LN2_HI;
    let lo = k * LN2_LO;
    let r = hi - lo;
    let c = (hi - r) - lo;
    let half_r = r * 0.5;
    let hxs = r * half_r;
    let r1 = 1.0
        + hxs
            * (EXPM1_Q1 + hxs * (EXPM1_Q2 + hxs * (EXPM1_Q3 + hxs * (EXPM1_Q4 + hxs * EXPM1_Q5))));
    let t = 3.0 - r1 * half_r;
    let e = hxs * ((r1 - t) / (6.0 - r * t));
    let unreduced = r - (r * e - hxs);
    let e = r * (e - c) - c - hxs;
    let k_minus_one = (r - e) * 0.5 - 0.5;
    let k_one = r
        .simd_lt(-0.25)
        .select((e - (r + 0.5)) * -2.0, (r - e) * 2.0 + 1.0);
    // expm1.rs builds 2^-k for k from 2 to 56 only, other lanes discard it
    let two_to_minus_k = power_of_two(-k);
    let two_to_k = power_of_two(k);
    let below_20 = (r - e + (1.0 - two_to_minus_k)) * two_to_k;
    let from_20 = (r - (e + two_to_minus_k) + 1.0) * two_to_k;
    let outside = scaled_by_power_of_two(r - e + 1.0, k) - 1.0;
    let in_range = k.simd_ge(0.0) & k.simd_le(56.0);
    let scaled = in_range.select(k.simd_lt(20.0).select(below_20, from_20), outside);
    k.simd_eq(0.0).select(
        unreduced,
        k.simd_eq(-1.0)
            .select(k_minus_one, k.simd_eq(1.0).select(k_one, scaled)),
    )
}

#[inline(always)]
pub(super) fn sinh<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let magnitude = x.abs();
    let t = expm1(simd, magnitude);
    let below_one = t * 2.0 - t * t / (t + 1.0);
    // t / (t + 1) is NaN for an infinite t, which sinh.rs sends to its own overflow branch
    let from_one = t.simd_eq(f64::INFINITY).select(t, t + t / (t + 1.0));
    let value = magnitude.simd_lt(1.0).select(below_one, from_one) * 0.5;
    magnitude
        .simd_lt(TWO_TO_MINUS_26)
        .select(magnitude, value)
        .copysign(x)
}

#[inline(always)]
pub(super) fn atan<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    atan2(simd, x, f64x4::splat(simd, 1.0))
}

const TWO_TO_26: f64 = 67_108_864.0;

#[inline(always)]
pub(super) fn asinh<S: Simd>(simd: S, x: f64x4<S>) -> f64x4<S> {
    let magnitude = x.abs();
    let squared = magnitude * magnitude;
    let moderate = magnitude + squared / ((squared + 1.0).sqrt() + 1.0);
    // asinh.rs takes log(x) + ln 2 from 2^26 on, where log1p(x - 1) is log(x) to the last bit
    let large = magnitude.simd_ge(TWO_TO_26);
    let logarithm = log1p_of_non_negative(simd, large.select(magnitude - 1.0, moderate));
    let logarithm = large.select(logarithm + LN_2, logarithm);
    magnitude
        .simd_lt(TWO_TO_MINUS_26)
        .select(magnitude, logarithm)
        .copysign(x)
}

#[cfg(test)]
mod tests {
    use fearless_simd::{Level, dispatch};

    use super::*;

    fn ulps(computed: f64, expected: f64) -> u64 {
        if computed == expected {
            return 0;
        }
        assert_eq!(
            computed.is_sign_negative(),
            expected.is_sign_negative(),
            "{computed} against {expected}"
        );
        computed.to_bits().abs_diff(expected.to_bits())
    }

    fn largest_ulps(
        inputs: &[[f64; 2]],
        lanes: impl Fn(Level, [f64; 4], [f64; 4]) -> [f64; 4],
        scalar: impl Fn(f64, f64) -> f64,
    ) -> u64 {
        inputs
            .chunks_exact(4)
            .map(|chunk| {
                let computed = lanes(
                    Level::new(),
                    std::array::from_fn(|lane| chunk[lane][0]),
                    std::array::from_fn(|lane| chunk[lane][1]),
                );
                (0..4)
                    .map(|lane| ulps(computed[lane], scalar(chunk[lane][0], chunk[lane][1])))
                    .max()
                    .unwrap()
            })
            .max()
            .unwrap()
    }

    fn spread(count: usize, low: f64, high: f64) -> impl Iterator<Item = f64> {
        (0..count).map(move |index| low + (high - low) * index as f64 / (count - 1) as f64)
    }

    macro_rules! unary_lanes {
        ($kernel:ident) => {
            |level: Level, x: [f64; 4], _: [f64; 4]| -> [f64; 4] {
                dispatch!(level, simd => {
                    let value = $kernel(simd, f64x4::from_slice(simd, &x));
                    std::array::from_fn(|lane| value.as_slice()[lane])
                })
            }
        };
    }

    fn powers_of_ten(low: i32, high: i32) -> impl Iterator<Item = f64> {
        (low * 10..high * 10).map(|exponent| 10f64.powf(f64::from(exponent) / 10.0))
    }

    fn lanes_of_sin_cos(level: Level, x: [f64; 4]) -> [[f64; 4]; 2] {
        dispatch!(level, simd => {
            let (sin_lanes, cos_lanes) = sin_cos(f64x4::from_slice(simd, &x));
            [sin_lanes, cos_lanes].map(|lanes| std::array::from_fn(|lane| lanes.as_slice()[lane]))
        })
    }

    #[test]
    fn sin_and_cos_stay_within_one_ulp_of_libm_below_sixteen() {
        let inputs: Vec<[f64; 2]> = spread(400_000, -16.0, 16.0).map(|x| [x, 0.0]).collect();
        let sin = largest_ulps(
            &inputs,
            |level, x, _| lanes_of_sin_cos(level, x)[0],
            |x, _| x.sin(),
        );
        let cos = largest_ulps(
            &inputs,
            |level, x, _| lanes_of_sin_cos(level, x)[1],
            |x, _| x.cos(),
        );
        assert!(sin <= 1 && cos <= 1, "sin {sin} ulps, cos {cos} ulps");
    }

    #[test]
    fn atan2_stays_within_two_ulps_of_libm() {
        let inputs: Vec<[f64; 2]> = spread(800, -1.5, 1.5)
            .flat_map(|y| spread(800, -1.5, 1.5).map(move |x| [y, x]))
            .chain([[0.0, 0.0], [-0.0, 0.0], [0.0, -0.0], [-0.0, -0.0]])
            .collect();
        let largest = largest_ulps(
            &inputs,
            |level, y, x| {
                dispatch!(level, simd => {
                    let angle = atan2(simd, f64x4::from_slice(simd, &y), f64x4::from_slice(simd, &x));
                    std::array::from_fn(|lane| angle.as_slice()[lane])
                })
            },
            f64::atan2,
        );
        assert!(largest <= 2, "{largest} ulps");
    }

    #[test]
    fn asinh_stays_within_two_ulps_of_libm() {
        let inputs: Vec<[f64; 2]> = spread(200_000, -40.0, 40.0)
            .chain(powers_of_ten(-30, 30).flat_map(|x| [x, -x]))
            .map(|x| [x, 0.0])
            .collect();
        let largest = largest_ulps(&inputs, unary_lanes!(asinh), |x, _| x.asinh());
        assert!(largest <= 2, "{largest} ulps");
    }

    #[test]
    fn exp_stays_within_one_ulp_of_libm() {
        let inputs: Vec<[f64; 2]> = spread(400_000, -708.0, 709.0)
            .chain(spread(200_000, -2.0, 2.0))
            .chain(powers_of_ten(-30, 0).flat_map(|x| [x, -x]))
            .map(|x| [x, 0.0])
            .collect();
        let largest = largest_ulps(&inputs, unary_lanes!(exp), |x, _| x.exp());
        assert!(largest <= 1, "{largest} ulps");
    }

    #[test]
    fn sinh_stays_within_two_ulps_of_libm() {
        let inputs: Vec<[f64; 2]> = spread(400_000, -700.0, 700.0)
            .chain(spread(200_000, -3.0, 3.0))
            .chain(powers_of_ten(-30, 0).flat_map(|x| [x, -x]))
            .map(|x| [x, 0.0])
            .collect();
        let largest = largest_ulps(&inputs, unary_lanes!(sinh), |x, _| x.sinh());
        assert!(largest <= 2, "{largest} ulps");
    }

    #[test]
    fn log_stays_within_one_ulp_of_libm() {
        let inputs: Vec<[f64; 2]> = powers_of_ten(-300, 300)
            .chain(spread(400_000, 0.01, 4.0))
            .map(|x| [x, 0.0])
            .collect();
        let largest = largest_ulps(&inputs, unary_lanes!(log), |x, _| x.ln());
        assert!(largest <= 1, "{largest} ulps");
    }

    #[test]
    fn atanh_stays_within_three_ulps_of_libm() {
        let inputs: Vec<[f64; 2]> = spread(400_000, -0.999, 0.999)
            .chain(powers_of_ten(-30, 0).flat_map(|x| [x * 0.99, -x * 0.99]))
            .map(|x| [x, 0.0])
            .collect();
        // std's atanh is 0.5 * ln_1p(2x / (1 - x)), which loses digits for negative x near -1
        let largest = largest_ulps(&inputs, unary_lanes!(atanh), |x, _| {
            x.abs().atanh().copysign(x)
        });
        // msvc's log1p, under std's atanh on windows, is 2 ulps off at x = -0.12381387203468008
        assert!(largest <= 3, "{largest} ulps");
    }
}
