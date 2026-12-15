// Math that gives the same bits on every machine. The flight is counted by the server and repeated by every client
// (mirror.rs) — native Rust, the browser's wasm, the bots — and to stay together for good all of them must get the same
// double from the same double. Adding, multiplying, dividing and sqrt are exact by IEEE 754 everywhere (and Rust never
// fuses a multiply with an add on its own); exp, log, sin, cos, cbrt and hypot are not: std takes them from the
// platform's libm. So the game takes these instead — fdlibm (Sun, 1993) line by line, as V8 has them, so the numbers
// are also the ones the JS server and pages had.
// (fdlibm's constants as it writes them, to the last digit, and its x - x for a NaN: clippy's taste does not apply)
#![allow(clippy::excessive_precision, clippy::approx_constant, clippy::eq_op)]

const fn hi(x: f64) -> u32 { (x.to_bits() >> 32) as u32 }
const fn lo(x: f64) -> u32 { x.to_bits() as u32 }
const fn with_hi(x: f64, h: u32) -> f64 { f64::from_bits(((h as u64) << 32) | (x.to_bits() & 0xffff_ffff)) }
const fn words(h: u32, l: u32) -> f64 { f64::from_bits(((h as u64) << 32) | l as u64) }

// e^x — fdlibm's __ieee754_exp: reduce to x = k·ln2 + r, |r| ≤ ln2/2, take e^r from a rational fit and put k into the
// exponent's bits. Under 1 ulp from the truth, and bit for bit what V8 gives on 4 million arguments but one (e^1: V8
// answers Math.E, fdlibm the double next to it).
pub fn exp(x: f64) -> f64 {
    const LN2_HI: f64 = 6.93147180369123816490e-01;
    const LN2_LO: f64 = 1.90821492927058770002e-10;
    const INV_LN2: f64 = 1.44269504088896338700e+00;
    const P1: f64 = 1.66666666666666019037e-01;
    const P2: f64 = -2.77777777770155933842e-03;
    const P3: f64 = 6.61375632143793436117e-05;
    const P4: f64 = -1.65339022054652515390e-06;
    const P5: f64 = 4.13813679705723846039e-08;
    const O_THRESHOLD: f64 = 7.09782712893383973096e+02;
    const U_THRESHOLD: f64 = -7.45133219101941108420e+02;
    const TWOM1000: f64 = 9.33263618503218878990e-302;
    let mut x = x;
    let mut hx = hi(x);
    let xsb = hx >> 31;
    hx &= 0x7fff_ffff;
    if hx >= 0x4086_2E42 {
        // |x| ≥ 709.78…: overflow, underflow, ±∞, NaN
        if hx >= 0x7ff0_0000 {
            return if x.is_nan() { x } else if xsb == 0 { x } else { 0.0 };
        }
        if x > O_THRESHOLD { return f64::INFINITY; }
        if x < U_THRESHOLD { return 0.0; }
    }
    let (mut hi_, mut lo_, mut k) = (0.0f64, 0.0f64, 0i32);
    if hx > 0x3fd6_2e42 {
        // |x| > ln2/2
        if hx < 0x3FF0_A2B2 {
            // and < 1.5·ln2
            hi_ = if xsb != 0 { x + LN2_HI } else { x - LN2_HI };
            lo_ = if xsb != 0 { -LN2_LO } else { LN2_LO };
            k = if xsb != 0 { -1 } else { 1 };
        } else {
            k = (INV_LN2 * x + if xsb != 0 { -0.5 } else { 0.5 }).trunc() as i32;
            hi_ = x - k as f64 * LN2_HI; // (exact)
            lo_ = k as f64 * LN2_LO;
        }
        x = hi_ - lo_;
    } else if hx < 0x3e30_0000 {
        // |x| < 2^-28
        return 1.0 + x;
    }
    let t = x * x;
    let c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    if k == 0 {
        return 1.0 - ((x * c) / (c - 2.0) - x);
    }
    let y = 1.0 - ((lo_ - (x * c) / (2.0 - c)) - hi_);
    // y·2^k: k into the exponent's bits (below 2^-1021 by way of 2^-1000, as fdlibm does)
    let small = k < -1021;
    let kk = if small { k + 1000 } else { k };
    let y = with_hi(y, hi(y).wrapping_add((kk << 20) as u32));
    if small { y * TWOM1000 } else { y }
}

// ln x — fdlibm's __ieee754_log (V8's base::ieee754::log): x = 2^k·(1+f), ln(1+f) from a fit in s = f/(2+f).
pub fn log(x: f64) -> f64 {
    const LN2_HI: f64 = 6.93147180369123816490e-01;
    const LN2_LO: f64 = 1.90821492927058770002e-10;
    const TWO54: f64 = 1.80143985094819840000e+16;
    const LG1: f64 = 6.666666666666735130e-01;
    const LG2: f64 = 3.999999999940941908e-01;
    const LG3: f64 = 2.857142874366239149e-01;
    const LG4: f64 = 2.222219843214978396e-01;
    const LG5: f64 = 1.818357216161805012e-01;
    const LG6: f64 = 1.531383769920937332e-01;
    const LG7: f64 = 1.479819860511658591e-01;
    let mut x = x;
    let mut hx = hi(x) as i32;
    let lx = lo(x);
    let mut k: i32 = 0;
    if hx < 0x0010_0000 {
        // x < 2^-1022
        if ((hx & 0x7fff_ffff) as u32 | lx) == 0 { return f64::NEG_INFINITY; } // log(±0) = -∞
        if hx < 0 { return f64::NAN; } // log(-#) = NaN
        k -= 54;
        x *= TWO54; // subnormal: scale up
        hx = hi(x) as i32;
    }
    if hx >= 0x7ff0_0000 { return x + x; }
    k += (hx >> 20) - 1023;
    hx &= 0x000f_ffff;
    let i = (hx + 0x95f64) & 0x10_0000;
    x = with_hi(x, (hx | (i ^ 0x3ff0_0000)) as u32); // normalize x or x/2
    k += i >> 20;
    let f = x - 1.0;
    if (0x000f_ffff & (2 + hx)) < 3 {
        // -2^-20 ≤ f < 2^-20
        if f == 0.0 {
            if k == 0 { return 0.0; }
            let dk = k as f64;
            return dk * LN2_HI + dk * LN2_LO;
        }
        let r = f * f * (0.5 - 0.33333333333333333 * f);
        if k == 0 { return f - r; }
        let dk = k as f64;
        return dk * LN2_HI - ((r - dk * LN2_LO) - f);
    }
    let s = f / (2.0 + f);
    let dk = k as f64;
    let z = s * s;
    let mut i = hx - 0x6147a;
    let w = z * z;
    let j = 0x6b851 - hx;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    i |= j;
    let r = t2 + t1;
    if i > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 { f - (hfsq - s * (hfsq + r)) } else { dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f) }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
    }
}

// the kernels of sin and cos on [-π/4, π/4]: x + y is the argument, y its tail from the reduction
fn kernel_cos(x: f64, y: f64) -> f64 {
    const C1: f64 = 4.16666666666666019037e-02;
    const C2: f64 = -1.38888888888741095749e-03;
    const C3: f64 = 2.48015872894767294178e-05;
    const C4: f64 = -2.75573143513906633035e-07;
    const C5: f64 = 2.08757232129817482790e-09;
    const C6: f64 = -1.13596475577881948265e-11;
    let ix = hi(x) & 0x7fff_ffff;
    if ix < 0x3e40_0000 && x as i32 == 0 { return 1.0; } // |x| < 2^-27
    let z = x * x;
    let r = z * (C1 + z * (C2 + z * (C3 + z * (C4 + z * (C5 + z * C6)))));
    if ix < 0x3FD3_3333 {
        // |x| < 0.3
        return 1.0 - (0.5 * z - (z * r - x * y));
    }
    let qx = if ix > 0x3fe9_0000 { 0.28125 } else { words(ix - 0x0020_0000, 0) }; // x/4
    let hz = 0.5 * z - qx;
    let a = 1.0 - qx;
    a - (hz - (z * r - x * y))
}

fn kernel_sin(x: f64, y: f64, iy: bool) -> f64 {
    const S1: f64 = -1.66666666666666324348e-01;
    const S2: f64 = 8.33333333332248946124e-03;
    const S3: f64 = -1.98412698298579493134e-04;
    const S4: f64 = 2.75573137070700676789e-06;
    const S5: f64 = -2.50507602534068634195e-08;
    const S6: f64 = 1.58969099521155010221e-10;
    let ix = hi(x) & 0x7fff_ffff;
    if ix < 0x3e40_0000 && x as i32 == 0 { return x; } // |x| < 2^-27
    let z = x * x;
    let v = z * x;
    let r = S2 + z * (S3 + z * (S4 + z * (S5 + z * S6)));
    if !iy { x + v * (S1 + z * r) } else { x - ((z * (0.5 * y - v * r) - y) - v * S1) }
}

// x reduced by multiples of π/2: (n, y0 + y1 = x - n·π/2). fdlibm's __ieee754_rem_pio2 for |x| up to 2^19·π/2 — the
// game's angles are a few turns; past that (Payne–Hanek's table) it is not needed and gives NaN.
fn rem_pio2(x: f64) -> (i32, f64, f64) {
    const INVPIO2: f64 = 6.36619772367581382433e-01;
    const PIO2_1: f64 = 1.57079632673412561417e+00;
    const PIO2_1T: f64 = 6.07710050650619224932e-11;
    const PIO2_2: f64 = 6.07710050630396597660e-11;
    const PIO2_2T: f64 = 2.02226624879595063154e-21;
    const PIO2_3: f64 = 2.02226624871116645580e-21;
    const PIO2_3T: f64 = 8.47842766036889956997e-32;
    const NPIO2_HW: [u32; 32] = [
        0x3FF921FB, 0x400921FB, 0x4012D97C, 0x401921FB, 0x401F6A7A, 0x4022D97C, 0x4025FDBB, 0x402921FB, 0x402C463A,
        0x402F6A7A, 0x4031475C, 0x4032D97C, 0x40346B9C, 0x4035FDBB, 0x40378FDB, 0x403921FB, 0x403AB41B, 0x403C463A,
        0x403DD85A, 0x403F6A7A, 0x40407E4C, 0x4041475C, 0x4042106C, 0x4042D97C, 0x4043A28C, 0x40446B9C, 0x404534AC,
        0x4045FDBB, 0x4046C6CB, 0x40478FDB, 0x404858EB, 0x404921FB,
    ];
    let hx = hi(x) as i32;
    let ix = (hx & 0x7fff_ffff) as u32;
    if ix <= 0x3FE9_21FB { return (0, x, 0.0); } // |x| ≤ π/4
    if ix < 0x4002_D97C {
        // |x| < 3π/4: n = ±1
        return if hx > 0 {
            let mut z = x - PIO2_1;
            if ix != 0x3FF9_21FB {
                let y0 = z - PIO2_1T;
                (1, y0, (z - y0) - PIO2_1T)
            } else {
                z -= PIO2_2;
                let y0 = z - PIO2_2T;
                (1, y0, (z - y0) - PIO2_2T)
            }
        } else {
            let mut z = x + PIO2_1;
            if ix != 0x3FF9_21FB {
                let y0 = z + PIO2_1T;
                (-1, y0, (z - y0) + PIO2_1T)
            } else {
                z += PIO2_2;
                let y0 = z + PIO2_2T;
                (-1, y0, (z - y0) + PIO2_2T)
            }
        };
    }
    if ix > 0x4139_21FB { return (0, f64::NAN, f64::NAN); }
    // medium size
    let mut t = x.abs();
    let n = (t * INVPIO2 + 0.5) as i32;
    let fn_ = n as f64;
    let mut r = t - fn_ * PIO2_1;
    let mut w = fn_ * PIO2_1T; // the first round good to 85 bits
    let y0;
    if n < 32 && ix != NPIO2_HW[(n - 1) as usize] {
        y0 = r - w; // quick check: no cancellation
    } else {
        let j = (ix >> 20) as i32;
        let mut y = r - w;
        let mut i = j - ((hi(y) >> 20) & 0x7ff) as i32;
        if i > 16 {
            // the second iteration, good to 118 bits
            t = r;
            w = fn_ * PIO2_2;
            r = t - w;
            w = fn_ * PIO2_2T - ((t - r) - w);
            y = r - w;
            i = j - ((hi(y) >> 20) & 0x7ff) as i32;
            if i > 49 {
                // the third, 151 bits: covers every case
                t = r;
                w = fn_ * PIO2_3;
                r = t - w;
                w = fn_ * PIO2_3T - ((t - r) - w);
                y = r - w;
            }
        }
        y0 = y;
    }
    let y1 = (r - y0) - w;
    if hx < 0 { (-n, -y0, -y1) } else { (n, y0, y1) }
}

pub fn cos(x: f64) -> f64 {
    let ix = hi(x) & 0x7fff_ffff;
    if ix <= 0x3FE9_21FB { return kernel_cos(x, 0.0); }
    if ix >= 0x7ff0_0000 { return x - x; }
    let (n, y0, y1) = rem_pio2(x);
    match n & 3 {
        0 => kernel_cos(y0, y1),
        1 => -kernel_sin(y0, y1, true),
        2 => -kernel_cos(y0, y1),
        _ => kernel_sin(y0, y1, true),
    }
}

pub fn sin(x: f64) -> f64 {
    let ix = hi(x) & 0x7fff_ffff;
    if ix <= 0x3FE9_21FB { return kernel_sin(x, 0.0, false); }
    if ix >= 0x7ff0_0000 { return x - x; }
    let (n, y0, y1) = rem_pio2(x);
    match n & 3 {
        0 => kernel_sin(y0, y1, true),
        1 => kernel_cos(y0, y1),
        2 => -kernel_sin(y0, y1, true),
        _ => -kernel_cos(y0, y1),
    }
}

// the cube root, as V8 has it (FreeBSD's s_cbrt.c): 5 bits by the exponent's bits, 23 by a polynomial, rounded away
// from zero to 23 bits, then one Newton step to 53
pub fn cbrt(x: f64) -> f64 {
    const B1: u32 = 715094163; // (1023-1023/3-0.03306235651)*2**20
    const B2: u32 = 696219795; // (1023-1023/3-54/3-0.03306235651)*2**20
    let p0 = f64::from_bits(0x3ffe03e6_0f61e692);
    let p1 = f64::from_bits(0xbffe28e0_92f02420);
    let p2 = f64::from_bits(0x3ff9f160_4a49d6c2);
    let p3 = f64::from_bits(0xbfe844cb_bee751d9);
    let p4 = f64::from_bits(0x3fc2b000_d4e4edd7);
    let mut hx = hi(x);
    let low = lo(x);
    let sign = hx & 0x8000_0000;
    hx ^= sign;
    if hx >= 0x7ff0_0000 { return x + x; } // NaN, ∞
    let mut t = if hx < 0x0010_0000 {
        // zero or subnormal
        if (hx | low) == 0 { return x; }
        let t = words(0x4350_0000, 0) * x; // 2**54 x
        words(sign | ((hi(t) & 0x7fff_ffff) / 3 + B2), 0)
    } else {
        words(sign | (hx / 3 + B1), 0)
    };
    let r = (t * t) * (t / x);
    t *= (p0 + r * (p1 + r * p2)) + ((r * r) * r) * (p3 + r * p4);
    t = f64::from_bits((t.to_bits().wrapping_add(0x8000_0000)) & 0xffff_ffff_c000_0000);
    let s = t * t; // exact
    let r = x / s;
    let w = t + t; // exact
    let r = (r - t) / (w + r);
    t + t * r
}

// the length of [x, y, z]: hypot's answer may differ between machines in the last bit, this one may not (no overflow
// to fear: the farthest thing in a system is ~1e13 m, its square ~1e26)
#[inline]
pub fn hypot3(x: f64, y: f64, z: f64) -> f64 { (x * x + y * y + z * z).sqrt() }

// JS's Math.round: the nearest whole number, a half up (toward +∞), -0 for what rounds to zero from below (as V8: the
// ceiling, one less when it is more than a half above)
#[inline]
pub fn round(x: f64) -> f64 {
    if !x.is_finite() { return x; }
    let c = x.ceil();
    if c - 0.5 > x { c - 1.0 } else { c }
}

// JS's Math.min and Math.max: NaN wins, and -0 is below +0
#[inline]
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { return f64::NAN; }
    if a == b { return if a.is_sign_negative() { a } else { b }; }
    if a < b { a } else { b }
}
#[inline]
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { return f64::NAN; }
    if a == b { return if a.is_sign_positive() { a } else { b }; }
    if a > b { a } else { b }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quarter_turns_table_is_n_times_half_pi() {
        // (the table's words are the high words of n·π/2)
        for n in 1..=32u32 {
            let v = n as f64 * std::f64::consts::FRAC_PI_2;
            let (_, y0, _) = rem_pio2(v);
            assert!(y0.abs() < 1e-9, "n = {n}");
        }
    }

    #[test]
    fn known_values() {
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(log(1.0), 0.0);
        assert_eq!(cos(0.0), 1.0);
        assert_eq!(sin(0.0), 0.0);
        assert_eq!(cbrt(27.0), 3.0);
        assert_eq!(cbrt(-8.0), -2.0);
        for &x in &[0.1, 0.5, 1.0, 2.5, 10.0, 100.0, 1e-5, 1e5] {
            assert!((exp(log(x)) / x - 1.0).abs() < 1e-14, "{x}");
            assert!((sin(x).powi(2) + cos(x).powi(2) - 1.0).abs() < 1e-14, "{x}");
            assert!((cbrt(x).powi(3) / x - 1.0).abs() < 1e-14, "{x}");
        }
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(0.49999999999999994), 0.0);
    }
}
