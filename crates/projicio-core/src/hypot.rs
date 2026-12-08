// adapted from libm src/math/hypot.rs, its port of CORE-MATH's binary64 hypot, copyright (c) 2022 Alexei Sibidanov, licensed under the MIT license, see LICENSES/libm-MIT.txt

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use hypot_without_fused_multiply_add as hypot;

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
fn square_rounding_error(value: f64, square: f64) -> f64 {
    // Dekker's product splits value into halves of 26 and 27 bits, so every product below is exact
    let scaled = 134_217_729.0 * value;
    let high = scaled - (scaled - value);
    let low = value - high;
    ((high * high - square) + 2.0 * high * low) + low * low
}

#[cfg(any(test, all(target_arch = "wasm32", target_os = "unknown")))]
pub(crate) fn hypot_without_fused_multiply_add(x: f64, y: f64) -> f64 {
    // wasm32 has no fused multiply-add instruction, so libm's hypot runs its three fma calls in software
    let emsk: u64 = 0x7ff << 52;
    if !x.is_finite() || !y.is_finite() {
        return x.hypot(y);
    }
    let u = x.abs().max(y.abs());
    let v = x.abs().min(y.abs());
    let mut xd: u64 = u.to_bits();
    let mut yd: u64 = v.to_bits();
    // libm's hypot takes zero, subnormal and far apart arguments on paths of their own
    if yd & emsk == 0 || xd - yd > 27 << 52 {
        return u.hypot(v);
    }
    let off: i64 = (0x3ff_i64 << 52) - (xd & emsk) as i64;
    xd = xd.wrapping_add(off as u64);
    yd = yd.wrapping_add(off as u64);
    let x = f64::from_bits(xd);
    let y = f64::from_bits(yd);
    let x2: f64 = x * x;
    let dx2: f64 = square_rounding_error(x, x2);
    let y2: f64 = y * y;
    let dy2: f64 = square_rounding_error(y, y2);
    let r2: f64 = x2 + y2;
    let ir2: f64 = 0.5 / r2;
    let dr2: f64 = ((x2 - r2) + y2) + (dx2 + dy2);
    let th: f64 = r2.sqrt();
    let rsqrt: f64 = th * ir2;
    let th2 = th * th;
    // th2 - r2 is exact as th2 is within a factor of two of r2, so this sum rounds once, as th.fma(th, -r2) does
    let dz: f64 = dr2 - ((th2 - r2) + square_rounding_error(th, th2));
    let tl: f64 = rsqrt * dz;
    let sum = th + tl;
    let tl = tl - (sum - th);
    let thd: u64 = sum.to_bits();
    let ex = thd & emsk;
    let ey = tl.abs().to_bits();
    let aidr: u64 = ey.wrapping_add(0x3fe_u64 << 52).wrapping_sub(ex);
    let mid: u64 = (aidr.wrapping_sub(0x3c90000000000000).wrapping_add(16)) >> 5;
    let unscaled = thd.wrapping_sub(off as u64);
    // libm's hypot settles results this close to a rounding boundary with integer arithmetic
    if mid == 0
        || !(0x39b0000000000000_u64..=0x3c9fffffffffff80_u64).contains(&aidr)
        || unscaled >= emsk
    {
        return u.hypot(v);
    }
    f64::from_bits(unscaled)
}

#[cfg(test)]
mod tests {
    use super::hypot_without_fused_multiply_add;

    #[test]
    fn matches_libm_correctly_rounded_hypot_where_glibc_and_the_plain_formula_differ() {
        // libm's hypot on wasm32 returns these, and glibc 2.44's hypot and sqrt(x * x + y * y) return a neighbouring double
        for (x, y, expected) in [
            (0.9659486913356696, -0.6431485370355352, 1.1604727118653164),
            (-1054928.4360396303, -5569993.306569757, 5669012.210288219),
            (
                3.59445456258516e-7,
                2.0036127683833514e-7,
                4.115163147205475e-7,
            ),
        ] {
            assert_eq!(hypot_without_fused_multiply_add(x, y), expected, "{x} {y}");
        }
    }

    #[test]
    fn handles_infinity_nan_zero_huge_and_far_apart_arguments() {
        assert_eq!(
            hypot_without_fused_multiply_add(f64::NAN, f64::INFINITY),
            f64::INFINITY
        );
        assert!(hypot_without_fused_multiply_add(f64::NAN, 1.0).is_nan());
        assert_eq!(hypot_without_fused_multiply_add(-3.0, 0.0), 3.0);
        assert_eq!(hypot_without_fused_multiply_add(1.0, 1e-30), 1.0);
        assert_eq!(hypot_without_fused_multiply_add(3e300, 4e300), 5e300);
    }
}
