//! Java's `StrictMath.exp` and `StrictMath.log`, ported line by line from OpenJDK 21's
//! `java/lang/FdLibm.java` (tag `jdk-21.0.5+11`: `Exp.compute` lines 2450-2513, `Log.compute` lines
//! 2581-2651), which `StrictMath.exp`/`log` call (StrictMath.java:273-296).
//!
//! The `libm` crate is not bit-identical: its `log` is musl's shortened variant of fdlibm's
//! (`log(0.5724090506692076)` differs in the last bit), and OpenNLP's beam scores and maxent
//! prior use `StrictMath.log` (Sequence.java:54, UniformPrior.java:47).

/// `__HI(x)`: the high 32 bits of `x` as a signed int.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // reinterpreting 32 bits
fn high(x: f64) -> i32 {
    (x.to_bits() >> 32) as u32 as i32
}

/// `__LO(x)`: the low 32 bits of `x` as a signed int.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // reinterpreting 32 bits
fn low(x: f64) -> i32 {
    x.to_bits() as u32 as i32
}

/// `__HI(x, high)`: `x` with its high 32 bits replaced.
#[allow(clippy::cast_sign_loss)] // reinterpreting the bits
fn with_high(x: f64, high: i32) -> f64 {
    f64::from_bits((x.to_bits() & 0x0000_0000_FFFF_FFFF) | (u64::from(high as u32) << 32))
}

const EXP_SIGNIF_BITS: i32 = 0x7fff_ffff;
const EXP_BITS: i32 = 0x7ff0_0000;

const LN2_HI: f64 = f64::from_bits(0x3FE6_2E42_FEE0_0000); // 0x1.62e42feep-1
const LN2_LO: f64 = f64::from_bits(0x3DEA_39EF_3579_3C76); // 0x1.a39ef35793c76p-33

const HUGE: f64 = 1.0e300;
const TWOM1000: f64 = f64::from_bits(0x0170_0000_0000_0000); // 0x1.0p-1000
const O_THRESHOLD: f64 = f64::from_bits(0x4086_2E42_FEFA_39EF); // 0x1.62e42fefa39efp9
const U_THRESHOLD: f64 = f64::from_bits(0xC087_4910_D52D_3051); // -0x1.74910d52d3051p9
const INVLN2: f64 = f64::from_bits(0x3FF7_1547_652B_82FE); // 0x1.71547652b82fep0
const HALF: [f64; 2] = [0.5, -0.5];
const LN2HI: [f64; 2] = [LN2_HI, -LN2_HI];
const LN2LO: [f64; 2] = [LN2_LO, -LN2_LO];
const P1: f64 = f64::from_bits(0x3FC5_5555_5555_553E); // 0x1.555555555553ep-3
const P2: f64 = f64::from_bits(0xBF66_C16C_16BE_BD93); // -0x1.6c16c16bebd93p-9
const P3: f64 = f64::from_bits(0x3F11_566A_AF25_DE2C); // 0x1.1566aaf25de2cp-14
const P4: f64 = f64::from_bits(0xBEBB_BD41_C5D2_6BF1); // -0x1.bbd41c5d26bf1p-20
const P5: f64 = f64::from_bits(0x3E66_3769_72BE_A4D0); // 0x1.6376972bea4d0p-25

/// `StrictMath.exp(x)` = $e^x$, fdlibm's `e_exp.c`: with $x = k \ln 2 + r$,
/// $e^x = 2^k \left(1 - \left(\frac{r c}{c - 2} - r\right)\right)$,
/// $c = r - r^2 (P_1 + r^2 (P_2 + r^2 (P_3 + r^2 (P_4 + r^2 P_5))))$.
#[allow(clippy::many_single_char_names)] // the names of the Java locals
pub(crate) fn exp(x: f64) -> f64 {
    let mut x = x;
    let mut hi = 0.0;
    let mut lo = 0.0;
    let mut k: i32 = 0;
    let mut hx = high(x);
    let xsb = usize::from(hx < 0);
    hx &= EXP_SIGNIF_BITS;

    if hx >= 0x4086_2E42 {
        if hx >= 0x7ff0_0000 {
            if ((hx & 0xfffff) | low(x)) != 0 {
                return x + x;
            }
            return if xsb == 0 { x } else { 0.0 };
        }
        if x > O_THRESHOLD {
            return HUGE * HUGE;
        }
        if x < U_THRESHOLD {
            return TWOM1000 * TWOM1000;
        }
    }

    if hx > 0x3fd6_2e42 {
        if hx < 0x3FF0_A2B2 {
            hi = x - LN2HI[xsb];
            lo = LN2LO[xsb];
            k = if xsb == 0 { 1 } else { -1 };
        } else {
            // Java's `(int)` truncates toward zero; |x| < 746 here, so no saturation.
            #[allow(clippy::cast_possible_truncation)]
            {
                k = (INVLN2 * x + HALF[xsb]) as i32;
            }
            let t = f64::from(k);
            hi = x - t * LN2HI[0];
            lo = t * LN2LO[0];
        }
        x = hi - lo;
    } else if hx < 0x3e30_0000 && HUGE + x > 1.0 {
        // |x| < 2^-28; `HUGE + x > 1.0` always holds and raises inexact in C.
        return 1.0 + x;
    }

    let t = x * x;
    let c = x - t * (P1 + t * (P2 + t * (P3 + t * (P4 + t * P5))));
    if k == 0 {
        return 1.0 - ((x * c) / (c - 2.0) - x);
    }
    let y = 1.0 - ((lo - (x * c) / (2.0 - c)) - hi);
    if k >= -1021 {
        with_high(y, high(y) + (k << 20))
    } else {
        with_high(y, high(y) + ((k + 1000) << 20)) * TWOM1000
    }
}

const TWO54: f64 = f64::from_bits(0x4350_0000_0000_0000); // 0x1.0p54
const LG1: f64 = f64::from_bits(0x3FE5_5555_5555_5593);
const LG2: f64 = f64::from_bits(0x3FD9_9999_9997_FA04);
const LG3: f64 = f64::from_bits(0x3FD2_4924_9422_9359);
const LG4: f64 = f64::from_bits(0x3FCC_71C5_1D8E_78AF);
const LG5: f64 = f64::from_bits(0x3FC7_4664_96CB_03DE);
const LG6: f64 = f64::from_bits(0x3FC3_9A09_D078_C69F);
const LG7: f64 = f64::from_bits(0x3FC2_F112_DF3E_5244);
/// The literal `0.33333333333333333`.
const THIRD: f64 = f64::from_bits(0x3FD5_5555_5555_5555);

/// `StrictMath.log(x)` = $\ln x$, fdlibm's `e_log.c`: with $x = 2^k (1 + f)$ and
/// $s = \frac{f}{2 + f}$, $\ln x = k \ln 2 + f - s (f - R(s^2))$, $R$ a degree-14 polynomial in
/// $s$ with coefficients $L_{g1} \dots L_{g7}$.
#[allow(clippy::many_single_char_names, clippy::eq_op)] // as in Java; `(x - x) / 0.0` makes NaN
pub(crate) fn log(x: f64) -> f64 {
    let mut x = x;
    let mut hx = high(x);
    let lx = low(x);
    let mut k: i32 = 0;
    if hx < 0x0010_0000 {
        if ((hx & EXP_SIGNIF_BITS) | lx) == 0 {
            return -TWO54 / 0.0;
        }
        if hx < 0 {
            return (x - x) / 0.0;
        }
        k -= 54;
        x *= TWO54;
        hx = high(x);
    }
    if hx >= EXP_BITS {
        return x + x;
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000f_ffff;
    let i = (hx + 0x9_5f64) & 0x10_0000;
    x = with_high(x, hx | (i ^ 0x3ff0_0000));
    k += i >> 20;
    let f = x - 1.0;
    if (0x000f_ffff & (2 + hx)) < 3 {
        if f == 0.0 {
            if k == 0 {
                return 0.0;
            }
            let dk = f64::from(k);
            return dk * LN2_HI + dk * LN2_LO;
        }
        let r = f * f * (0.5 - THIRD * f);
        if k == 0 {
            return f - r;
        }
        let dk = f64::from(k);
        return dk * LN2_HI - ((r - dk * LN2_LO) - f);
    }
    let s = f / (2.0 + f);
    let dk = f64::from(k);
    let z = s * s;
    let mut i = hx - 0x6_147a;
    let w = z * z;
    let j = 0x6b851 - hx;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    i |= j;
    let r = t2 + t1;
    if i > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 {
            f - (hfsq - s * (hfsq + r))
        } else {
            dk * LN2_HI - ((hfsq - (s * (hfsq + r) + dk * LN2_LO)) - f)
        }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_HI - ((s * (f - r) - dk * LN2_LO) - f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_values() {
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(exp(f64::NEG_INFINITY), 0.0);
        assert_eq!(exp(1000.0), f64::INFINITY);
        assert!(exp(f64::NAN).is_nan());
        assert_eq!(log(1.0), 0.0);
        assert_eq!(log(0.0), f64::NEG_INFINITY);
        assert!(log(-1.0).is_nan());
        assert_eq!(log(f64::INFINITY), f64::INFINITY);
        assert!((log(0.5) + std::f64::consts::LN_2).abs() < 1e-16);
        assert!((exp(1.0) - std::f64::consts::E).abs() < 1e-15);
    }

    #[test]
    fn last_bit_where_libm_differs() {
        // StrictMath.log(0.5724090506692076) from `OpenNlpProbe.java math` on Java 21.0.13.
        let x = f64::from_bits(0x3fe2_512c_c911_e07d);
        assert_eq!(log(x).to_bits(), 0xbfe1_da54_13f7_0272);
        assert_eq!(exp(x).to_bits(), 0x3ffc_5c4a_8c2b_60e8);
    }
}
