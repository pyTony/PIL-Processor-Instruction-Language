//! Finite, normalized x87 register arithmetic without host floating point.
//! Phase 3 deliberately supports the default 64-bit precision and
//! round-to-nearest-even only. NaNs, infinities, denormals, exceptional
//! exponent ranges and other control-word modes must not execute silently.
use super::{Arithmetic, Extended80};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathError {
    InvalidOperation,
    Denormal,
    Overflow { value: Extended80, inexact: bool, rounded_up: bool },
    Underflow { value: Extended80, inexact: bool, rounded_up: bool },
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Computed {
    pub value: Extended80,
    pub inexact: bool,
    pub rounded_up: bool,
    pub zero_divide: bool,
}

pub const QNAN_INDEFINITE: Extended80 = Extended80::from_bits(0xc000_0000_0000_0000, 0xffff);

pub fn is_qnan(value: Extended80) -> bool {
    (value.sign_exponent & 0x7fff) == 0x7fff && (value.significand & (3u64 << 62)) == (3u64 << 62)
}

pub fn is_snan(value: Extended80) -> bool {
    (value.sign_exponent & 0x7fff) == 0x7fff
        && (value.significand & (3u64 << 62)) == (2u64 << 62)
        && (value.significand & ((1u64 << 62) - 1)) != 0
}

pub fn masked_invalid_nan(a: Extended80, b: Extended80) -> Extended80 {
    let invalid_encoding = |v: Extended80| {
        (v.sign_exponent & 0x7fff) > 0 && v.significand & (1u64 << 63) == 0
    };
    if invalid_encoding(a) || invalid_encoding(b) {
        return QNAN_INDEFINITE;
    }
    let quieten = |v: Extended80| Extended80::from_bits(v.significand | (1u64 << 62), v.sign_exponent);
    let a_nan = is_qnan(a) || is_snan(a);
    let b_nan = is_qnan(b) || is_snan(b);
    match (a_nan, b_nan) {
        (true, true) => {
            let qa = quieten(a);
            let qb = quieten(b);
            if qa.significand >= qb.significand { qa } else { qb }
        }
        (true, false) => quieten(a),
        (false, true) => quieten(b),
        (false, false) => QNAN_INDEFINITE,
    }
}

fn is_infinity(value: Extended80) -> Option<bool> {
    ((value.sign_exponent & 0x7fff) == 0x7fff && value.significand == (1u64 << 63))
        .then_some(value.sign_exponent & 0x8000 != 0)
}

fn is_signaling_or_invalid_special(value: Extended80) -> bool {
    let exp = value.sign_exponent & 0x7fff;
    if exp == 0 {
        return false;
    }
    if exp < 0x7fff {
        return value.significand & (1u64 << 63) == 0;
    }
    // 80387: J=0 at exponent 7FFFh is an invalid encoding; J=1, bit 62=0 and
    // non-zero low bits is an SNaN. Quiet NaNs (J=1, bit 62=1) stay separate.
    if value.significand & (1u64 << 63) == 0 {
        return true;
    }
    value.significand & (1u64 << 62) == 0 && value.significand & ((1u64 << 62) - 1) != 0
}

fn split(value: Extended80) -> Result<(bool, i32, u64), MathError> {
    let sign = value.sign_exponent & 0x8000 != 0;
    let exp = i32::from(value.sign_exponent & 0x7fff);
    if exp == 0 && value.significand == 0 {
        return Ok((sign, 0, 0));
    }
    if exp == 0 {
        return Err(MathError::Denormal);
    }
    if is_signaling_or_invalid_special(value) {
        return Err(MathError::InvalidOperation);
    }
    if exp == 0x7fff {
        return Err(MathError::Unsupported);
    }
    Ok((sign, exp, value.significand))
}

fn exact(value: Extended80) -> Computed {
    Computed { value, inexact: false, rounded_up: false, zero_divide: false }
}

fn signed_zero(negative: bool) -> Computed {
    exact(Extended80::from_bits(0, if negative { 0x8000 } else { 0 }))
}

/// Preserve a sticky bit when aligning significands; shifts can span the
/// entire 80387 exponent range, far beyond the host integer width.
fn shift_jam(value: u128, shift: u32) -> u128 {
    if shift == 0 { return value; }
    if shift >= 128 { return u128::from(value != 0); }
    (value >> shift) | u128::from(value & ((1u128 << shift) - 1) != 0)
}

fn precision_drop_bits(control: u16) -> Result<u32, MathError> {
    match control & 0x0300 {
        0x0300 => Ok(0),
        0x0200 => Ok(11),
        0x0000 => Ok(40),
        _ => Err(MathError::Unsupported),
    }
}

fn finish(negative: bool, mut exponent: i32, mut significand: u64,
          rem_nonzero: bool, rem_gt_half: bool, rem_eq_half: bool,
          drop_bits: u32, rc: u16) -> Result<Computed, MathError> {
    let (inexact, rounded_up) = if drop_bits == 0 {
        let up = match rc & 3 {
            0 => rem_gt_half || (rem_eq_half && (significand & 1 != 0)),
            1 => negative && rem_nonzero,
            2 => !negative && rem_nonzero,
            _ => false,
        };
        if up {
            let (value, carry) = significand.overflowing_add(1);
            significand = if carry { 1u64 << 63 } else { value };
            if carry { exponent += 1; }
        }
        (rem_nonzero, up)
    } else if drop_bits >= 64 {
        (significand != 0 || rem_nonzero, false)
    } else {
        let low_mask = (1u64 << drop_bits) - 1;
        let low = significand & low_mask;
        let half = 1u64 << (drop_bits - 1);
        let sig_trunc = significand & !low_mask;
        let inexact = low != 0 || rem_nonzero;
        let up = match rc & 3 {
            0 => low > half || (low == half && (rem_nonzero || ((sig_trunc >> drop_bits) & 1 != 0))),
            1 => negative && inexact,
            2 => !negative && inexact,
            _ => false,
        };
        significand = sig_trunc;
        if up {
            let (value, carry) = significand.overflowing_add(1u64 << drop_bits);
            significand = if carry { 1u64 << 63 } else { value };
            if carry { exponent += 1; }
        }
        (inexact, up)
    };
    // 80387 unmasked overflow/underflow bias adjustment is +/-24576 (0x6000).
    let sign_bit = if negative { 0x8000 } else { 0 };
    if exponent >= 0x7fff {
        let adjusted = exponent - 0x6000;
        if (1..0x7fff).contains(&adjusted) {
            return Err(MathError::Overflow {
                value: Extended80::from_bits(significand, adjusted as u16 | sign_bit),
                inexact,
                rounded_up,
            });
        }
        return Err(MathError::Unsupported);
    }
    if exponent <= 0 {
        let adjusted = exponent + 0x6000;
        if (1..0x7fff).contains(&adjusted) {
            return Err(MathError::Underflow {
                value: Extended80::from_bits(significand, adjusted as u16 | sign_bit),
                inexact,
                rounded_up,
            });
        }
        return Err(MathError::Unsupported);
    }
    Ok(Computed {
        value: Extended80::from_bits(significand, exponent as u16 | sign_bit),
        inexact,
        rounded_up,
        zero_divide: false,
    })
}

/// Compute a op b. The caller checks precision exception masks before
/// committing either the destination or the x87 status word.
pub fn calculate(operation: Arithmetic, a: Extended80, b: Extended80,
                 control: u16) -> Result<Computed, MathError> {
    // PC=11 (64-bit), PC=10 (53-bit), PC=00 (24-bit); all four x87 rounding modes (RC=0..3).
    let drop_bits = precision_drop_bits(control)?;
    let rc = (control >> 10) & 3;
    let (orig_a, orig_b) = (a, b);
    let (a, b, subtract, multiply, divide) = match operation {
        Arithmetic::Add => (a, b, false, false, false),
        Arithmetic::Multiply => (a, b, false, true, false),
        Arithmetic::Subtract => (a, b, true, false, false),
        Arithmetic::ReverseSubtract => (b, a, true, false, false),
        Arithmetic::Divide => (a, b, false, false, true),
        Arithmetic::ReverseDivide => (b, a, false, false, true),
    };
    if is_signaling_or_invalid_special(a) || is_signaling_or_invalid_special(b) {
        return Err(MathError::InvalidOperation);
    }
    let is_denormal = |v: Extended80| (v.sign_exponent & 0x7fff) == 0 && v.significand != 0;
    if is_denormal(orig_a) || is_denormal(orig_b) {
        return Err(MathError::Denormal);
    }
    if is_qnan(orig_a) || is_qnan(orig_b) {
        let propagated = if is_qnan(orig_a) && is_qnan(orig_b) {
            if orig_a.significand >= orig_b.significand { orig_a } else { orig_b }
        } else if is_qnan(orig_a) { orig_a } else { orig_b };
        return Ok(exact(propagated));
    }
    let a_zero = (a.sign_exponent & 0x7fff) == 0 && a.significand == 0;
    let b_zero = (b.sign_exponent & 0x7fff) == 0 && b.significand == 0;
    if let (Some(a_inf), Some(b_inf)) = (is_infinity(a), is_infinity(b)) {
        if divide || (!multiply && a_inf != (b_inf ^ subtract)) {
            return Err(MathError::InvalidOperation);
        }
    }
    if multiply && ((is_infinity(a).is_some() && b_zero) || (a_zero && is_infinity(b).is_some())) {
        return Err(MathError::InvalidOperation);
    }
    let a_inf = is_infinity(a);
    let b_inf = is_infinity(b);
    if a_inf.is_some() || b_inf.is_some() {
        let a_neg = a.sign_exponent & 0x8000 != 0;
        let b_neg = b.sign_exponent & 0x8000 != 0;
        let infinity = |neg: bool| {
            exact(Extended80::from_bits(1u64 << 63, if neg { 0xffff } else { 0x7fff }))
        };
        return Ok(if divide {
            if a_inf.is_some() { infinity(a_neg ^ b_neg) } else { signed_zero(a_neg ^ b_neg) }
        } else if multiply {
            infinity(a_neg ^ b_neg)
        } else if a_inf.is_some() {
            infinity(a_neg)
        } else {
            infinity(b_neg ^ subtract)
        });
    }
    let (asign, ae, av) = split(a)?;
    let (bsign, be, bv) = split(b)?;
    if divide {
        // av and bv are normalized 64-bit integers. Long division in u128
        // yields the 64 significand bits and the exact remainder, which
        // suffices for correct nearest-even rounding without host floats.
        // 0/0 is an invalid operation; finite nonzero / 0 produces signed
        // infinity when ZE is masked in the caller.
        if av == 0 && bv == 0 { return Err(MathError::InvalidOperation); }
        if bv == 0 {
            return Ok(Computed {
                value: Extended80::from_bits(1u64 << 63,
                    0x7fff | if asign ^ bsign { 0x8000 } else { 0 }),
                inexact: false,
                rounded_up: false,
                zero_divide: true,
            });
        }
        if av == 0 { return Ok(signed_zero(asign ^ bsign)); }
        let low = av < bv;
        let exponent = ae - be + 16383 - i32::from(low);
        let numerator = u128::from(av) << if low { 64 } else { 63 };
        let q = numerator / u128::from(bv);
        let rem = numerator % u128::from(bv);
        debug_assert!((1u128 << 63..1u128 << 64).contains(&q));
        let doubled = rem * 2;
        return finish(asign ^ bsign, exponent, q as u64,
                      rem != 0, doubled > u128::from(bv), doubled == u128::from(bv), drop_bits, rc);
    }
    if multiply {
        let negative = asign ^ bsign;
        if av == 0 || bv == 0 { return Ok(signed_zero(negative)); }
        let product = u128::from(av) * u128::from(bv);
        let shift = if product & (1u128 << 127) != 0 { 64 } else { 63 };
        let exponent = ae + be - 16383 + if shift == 64 { 1 } else { 0 };
        let significand = (product >> shift) as u64;
        let discarded = product & ((1u128 << shift) - 1);
        let midpoint = 1u128 << (shift - 1);
        return finish(negative, exponent, significand,
                      discarded != 0, discarded > midpoint, discarded == midpoint, drop_bits, rc);
    }

    let bsign = bsign ^ subtract;
    if av == 0 && bv == 0 {
        let neg = if asign == bsign { asign } else { rc == 1 };
        return Ok(signed_zero(neg));
    }
    if av == 0 {
        return Ok(exact(Extended80::from_bits(bv,
            be as u16 | if bsign { 0x8000 } else { 0 })));
    }
    if bv == 0 {
        return Ok(exact(Extended80::from_bits(av,
            ae as u16 | if asign { 0x8000 } else { 0 })));
    }

    let (large_e, large, large_sign, small_e, small, small_sign) =
        if ae >= be {
            (ae, av, asign, be, bv, bsign)
        } else {
            (be, bv, bsign, ae, av, asign)
        };
    let left = u128::from(large) << 3;
    let right = shift_jam(u128::from(small) << 3, (large_e - small_e) as u32);
    let mut exponent = large_e;
    let (mut magnitude, negative) = if large_sign == small_sign {
        (left + right, large_sign)
    } else if left >= right {
        (left - right, large_sign)
    } else {
        (right - left, small_sign)
    };
    if magnitude == 0 { return Ok(signed_zero(rc == 1)); }
    // The hidden integer bit is at position 66 with three guard/round/sticky
    // bits below it. A carry out of bit 66 increases the exponent.
    if magnitude >= (1u128 << 67) {
        magnitude = shift_jam(magnitude, 1);
        exponent += 1;
    }
    while magnitude < (1u128 << 66) {
        magnitude <<= 1;
        exponent -= 1;
    }
    let significand = (magnitude >> 3) as u64;
    let discarded = magnitude & 7;
    finish(negative, exponent, significand, discarded != 0, discarded > 4, discarded == 4, drop_bits, rc)
}

fn split_comparable(value: Extended80) -> Result<(bool, i32, u64), MathError> {
    let sign = value.sign_exponent & 0x8000 != 0;
    let exp = i32::from(value.sign_exponent & 0x7fff);
    if exp == 0x7fff {
        if value.significand == (1u64 << 63) {
            return Ok((sign, 0x7fff, value.significand));
        }
        return Err(MathError::InvalidOperation);
    }
    split(value)
}

/// Ordered comparisons of finite normalized values and affine infinities.
/// Reject NaNs and unmodelled denormals rather than inventing x87 condition codes.
pub fn compare(a: Extended80, b: Extended80) -> Result<Ordering, MathError> {
    let (negative_a, exponent_a, significand_a) = split_comparable(a)?;
    let (negative_b, exponent_b, significand_b) = split_comparable(b)?;
    if significand_a == 0 && significand_b == 0 { return Ok(Ordering::Equal); }
    if negative_a != negative_b {
        return Ok(if negative_a { Ordering::Less } else { Ordering::Greater });
    }
    let mag = (exponent_a, significand_a).cmp(&(exponent_b, significand_b));
    Ok(if negative_a { mag.reverse() } else { mag })
}

fn int_to_ext80(value: i32) -> Extended80 {
    if value == 0 { return Extended80::default(); }
    let mag = value.unsigned_abs();
    let shift = mag.leading_zeros();
    let sig = u64::from(mag) << (shift + 32);
    let exp = (0x3fff + 31 - shift as i32) as u16 | if value < 0 { 0x8000 } else { 0 };
    Extended80::from_bits(sig, exp)
}

/// Compute `y * log2(1 + x)` for FYL2XP1 using pure integer x87 arithmetic.
pub fn fyl2xp1(y: Extended80, x: Extended80, control: u16) -> Result<Computed, MathError> {
    if (control & 0x0300) == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (y_neg, _, y_sig) = split(y)?;
    let (x_neg, _, x_sig) = split(x)?;
    if x_sig == 0 || y_sig == 0 {
        return Ok(signed_zero(y_neg ^ x_neg));
    }
    const CW: u16 = 0x037f;
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    let two = Extended80::from_bits(1u64 << 63, 0x4000);
    let one_plus_x = calculate(Arithmetic::Add, one, x, CW)?.value;
    let (neg, exp, sig) = split(one_plus_x)?;
    if neg || sig == 0 {
        return Err(MathError::Unsupported);
    }
    let mut k = exp - 0x3fff;
    let mut m_exp = 0x3fffu16;
    if sig >= 0xb504_f333_f9de_6484 {
        m_exp = 0x3ffe;
        k += 1;
    }
    let m = Extended80::from_bits(sig, m_exp);
    let t = calculate(Arithmetic::Subtract, m, one, CW)?.value;
    let denom = calculate(Arithmetic::Add, two, t, CW)?.value;
    let u = calculate(Arithmetic::Divide, t, denom, CW)?.value;
    let u2 = calculate(Arithmetic::Multiply, u, u, CW)?.value;
    let mut term = u;
    let mut acc = u;
    for n in 1..=14i32 {
        term = calculate(Arithmetic::Multiply, term, u2, CW)?.value;
        let part = calculate(Arithmetic::Divide, term, int_to_ext80(2 * n + 1), CW)?.value;
        acc = calculate(Arithmetic::Add, acc, part, CW)?.value;
    }
    let ln_m = calculate(Arithmetic::Multiply, two, acc, CW)?.value;
    let log2_e = Extended80::from_bits(0xb8aa_3b29_5c17_f0bc, 0x3fff);
    let log2_m = calculate(Arithmetic::Multiply, ln_m, log2_e, CW)?.value;
    let log2_1px = if k == 0 {
        log2_m
    } else {
        calculate(Arithmetic::Add, int_to_ext80(k), log2_m, CW)?.value
    };
    let mut result = calculate(Arithmetic::Multiply, y, log2_1px, control)?;
    result.inexact = true;
    Ok(result)
}

/// Compute `y * log2(x)` for FYL2X using pure integer x87 arithmetic.
pub fn fyl2x(y: Extended80, x: Extended80, control: u16) -> Result<Computed, MathError> {
    if (control & 0x0300) == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (y_neg, _, y_sig) = split(y)?;
    let (x_neg, exp, x_sig) = split(x)?;
    if x_neg || x_sig == 0 {
        return Err(MathError::Unsupported);
    }
    if y_sig == 0 {
        return Ok(signed_zero(y_neg));
    }
    const CW: u16 = 0x037f;
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    let two = Extended80::from_bits(1u64 << 63, 0x4000);
    let mut k = exp - 0x3fff;
    let mut m_exp = 0x3fffu16;
    if x_sig >= 0xb504_f333_f9de_6484 {
        m_exp = 0x3ffe;
        k += 1;
    }
    let m = Extended80::from_bits(x_sig, m_exp);
    let t = calculate(Arithmetic::Subtract, m, one, CW)?.value;
    let denom = calculate(Arithmetic::Add, two, t, CW)?.value;
    let u = calculate(Arithmetic::Divide, t, denom, CW)?.value;
    let u2 = calculate(Arithmetic::Multiply, u, u, CW)?.value;
    let mut term = u;
    let mut acc = u;
    for n in 1..=14i32 {
        term = calculate(Arithmetic::Multiply, term, u2, CW)?.value;
        let part = calculate(Arithmetic::Divide, term, int_to_ext80(2 * n + 1), CW)?.value;
        acc = calculate(Arithmetic::Add, acc, part, CW)?.value;
    }
    let ln_m = calculate(Arithmetic::Multiply, two, acc, CW)?.value;
    let log2_e = Extended80::from_bits(0xb8aa_3b29_5c17_f0bc, 0x3fff);
    let log2_m = calculate(Arithmetic::Multiply, ln_m, log2_e, CW)?.value;
    let log2_x = if k == 0 {
        log2_m
    } else {
        calculate(Arithmetic::Add, int_to_ext80(k), log2_m, CW)?.value
    };
    let mut result = calculate(Arithmetic::Multiply, y, log2_x, control)?;
    result.inexact = true;
    Ok(result)
}
/// Scale `st0` by `2^(truncate(st1))` for FSCALE (`D9 FD`), leaving `st1` unchanged.
pub fn fscale(st0: Extended80, st1: Extended80, control: u16) -> Result<Computed, MathError> {
    if (control & 0x0300) == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (neg0, raw_exp0, sig0) = split(st0)?;
    let (neg1, raw_exp1, sig1) = split(st1)?;
    let exp0 = raw_exp0 & 0x7fff;
    let exp1 = raw_exp1 & 0x7fff;
    if sig0 == 0 {
        return Ok(exact(Extended80::from_bits(0, if neg0 { 0x8000 } else { 0 })));
    }
    let trunc_n: i64 = if sig1 == 0 || exp1 < 0x3fff {
        0
    } else {
        let unbiased1 = i64::from(exp1) - 16383;
        if unbiased1 >= 63 {
            return Err(MathError::Unsupported);
        }
        let mag = (sig1 >> (63 - unbiased1)) as i64;
        if neg1 || (st1.sign_exponent & 0x8000) != 0 {
            -mag
        } else {
            mag
        }
    };
    if !(-16384..=16384).contains(&trunc_n) {
        return Err(MathError::Unsupported);
    }
    let new_exp = i64::from(exp0) + trunc_n;
    if !(1..=0x7ffe).contains(&new_exp) {
        return Err(MathError::Unsupported);
    }
    let sign_bit = if neg0 { 0x8000 } else { 0 };
    Ok(exact(Extended80::from_bits(sig0, (new_exp as u16) | sign_bit)))
}
/// x87 F2XM1: compute 2^x - 1 for -1 <= x <= 1, without host floats.
/// Evaluate exp(x*ln(2))-1 directly to avoid subtracting nearly equal
/// floating-point numbers near zero. The internal arithmetic is the existing
/// 80-bit nearest-even engine; unsupported rounding/exceptions stay explicit.
/// This is a finite-range approximation, not a correctly-rounded transcendental.
pub fn f2xm1(x: Extended80, control: u16) -> Result<Computed, MathError> {
    if control & 0x0300 == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (negative, exp, sig) = split(x)?;
    if sig == 0 { return Ok(signed_zero(negative)); }
    const CW: u16 = 0x037f;
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    if exp > 0x3fff || (exp == 0x3fff && sig != 1u64 << 63) {
        return Err(MathError::Unsupported);
    }
    if exp == 0x3fff {
        return Ok(exact(if negative {
            Extended80::from_bits(1u64 << 63, 0xbffe) // -1/2
        } else { one })); // 2^1 - 1
    }
    // 80-bit rounded ln(2), not an f64 approximation.
    let ln2 = Extended80::from_bits(0xb172_17f7_d1cf_79ac, 0x3ffe);
    let y = calculate(Arithmetic::Multiply, x, ln2, CW)?.value;
    // For tiny x every nonlinear term is below the 80-bit precision of y.
    // Avoid squaring an exponent that would underflow the normal range.
    if (y.sign_exponent & 0x7fff) < 0x3fff - 72 {
        return Ok(Computed { value: y, inexact: true, rounded_up: false, zero_divide: false });
    }
    let mut sum = y;
    let mut term = y;
    // expm1(y) = y + y^2/2! + ...; |y| < ln(2).
    // The tail beyond 32 terms is < 2^-150 for this domain.
    // Stop when the next term is too small to change the 64-bit sum.
    for n in 2..=32i32 {
        let next = calculate(Arithmetic::Multiply, term, y, CW)?.value;
        term = calculate(Arithmetic::Divide, next, int_to_ext80(n), CW)?.value;
        let (_, term_exp, term_sig) = split(term)?;
        let (_, sum_exp, _) = split(sum)?;
        if term_sig == 0 || term_exp + 72 < sum_exp { break; }
        sum = calculate(Arithmetic::Add, sum, term, CW)?.value;
    }
    // Honor destination precision using the same operation as other x87
    // transcendental helpers, while avoiding hidden host-float arithmetic.
    let mut result = calculate(Arithmetic::Multiply, sum, one, control)?;
    result.inexact = true;
    Ok(result)
}

/// Round `x` to an integer according to the x87 rounding control (`RC`).
pub fn frndint(x: Extended80, control: u16) -> Result<Computed, MathError> {
    if is_signaling_or_invalid_special(x) {
        return Err(MathError::InvalidOperation);
    }
    if (x.sign_exponent & 0x7fff) == 0 && x.significand != 0 {
        return Err(MathError::Denormal);
    }
    if is_qnan(x) || is_infinity(x).is_some() {
        return Ok(exact(x));
    }
    let (negative, exp, sig) = split(x)?;
    if exp == 0 && sig == 0 {
        return Ok(exact(x));
    }
    let unbiased = exp - 16383;
    if unbiased >= 63 {
        return Ok(exact(x));
    }
    let rc = (control >> 10) & 3;
    if unbiased < 0 {
        let round_away = match rc {
            0 => unbiased == -1 && sig > (1u64 << 63),
            1 => negative,
            2 => !negative,
            _ => false,
        };
        let value = if round_away {
            Extended80::from_bits(1u64 << 63, 0x3fff | if negative { 0x8000 } else { 0 })
        } else {
            Extended80::from_bits(0, if negative { 0x8000 } else { 0 })
        };
        return Ok(Computed { value, inexact: true, rounded_up: round_away, zero_divide: false });
    }
    let frac_bits = (63 - unbiased) as u32;
    let mask = (1u64 << frac_bits) - 1;
    let frac = sig & mask;
    if frac == 0 {
        return Ok(exact(x));
    }
    let mut int_sig = sig & !mask;
    let mut out_exp = exp;
    let half = 1u64 << (frac_bits - 1);
    let round_away = match rc {
        0 => frac > half || (frac == half && ((int_sig >> frac_bits) & 1 != 0)),
        1 => negative,
        2 => !negative,
        _ => false,
    };
    if round_away {
        let (v, carry) = int_sig.overflowing_add(1u64 << frac_bits);
        int_sig = if carry { 1u64 << 63 } else { v };
        if carry { out_exp += 1; }
    }
    Ok(Computed {
        value: Extended80::from_bits(int_sig, out_exp as u16 | if negative { 0x8000 } else { 0 }),
        inexact: true,
        rounded_up: round_away,
        zero_divide: false,
    })
}
/// x87 FSQRT (`D9 FA`): compute `sqrt(st0)` in-place on `ST(0)`.
pub fn fsqrt(x: Extended80, control: u16) -> Result<Computed, MathError> {
    let drop_bits = precision_drop_bits(control)?;
    let rc = (control >> 10) & 3;
    if is_signaling_or_invalid_special(x) {
        return Err(MathError::InvalidOperation);
    }
    if (x.sign_exponent & 0x7fff) == 0 && x.significand != 0 {
        return Err(MathError::Denormal);
    }
    if is_qnan(x) {
        return Ok(exact(x));
    }
    if let Some(neg) = is_infinity(x) {
        return if neg { Err(MathError::InvalidOperation) } else { Ok(exact(x)) };
    }
    let (neg, raw_exp, sig) = split(x)?;
    let exp = raw_exp & 0x7fff;
    if exp == 0 && sig == 0 {
        return Ok(signed_zero(neg));
    }
    if neg {
        return Err(MathError::InvalidOperation);
    }
    if exp == 0x7fff {
        return Err(MathError::Unsupported);
    }
    let unbiased = i32::from(exp) - 16383;
    let odd = unbiased.rem_euclid(2) != 0;
    let out_exp = 16383 + unbiased.div_euclid(2);
    let radicand: u128 = u128::from(sig) << (63 + u32::from(odd));
    let mut q: u64 = 0;
    let mut rem: u128 = radicand;
    for bit in (0..64).rev() {
        let candidate_bit: u128 = 1u128 << bit;
        let test_sub: u128 = ((u128::from(q) << 1) | candidate_bit) << bit;
        if rem >= test_sub {
            rem -= test_sub;
            q |= 1u64 << bit;
        }
    }
    let exact_sqrt = rem == 0;
    finish(false, out_exp, q, !exact_sqrt, rem > u128::from(q), false, drop_bits, rc)
}
/// Compute `sin(x)` (`cos == false`) or `cos(x)` (`cos == true`) in pure integer x87 arithmetic.
pub fn sin_cos(x: Extended80, cos: bool, control: u16) -> Result<Computed, MathError> {
    if (control & 0x0300) == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (negative, exp, sig) = split(x)?;
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    if exp == 0 && sig == 0 {
        return Ok(if cos { exact(one) } else { signed_zero(negative) });
    }
    if exp - 16383 >= 62 {
        return Err(MathError::Unsupported);
    }
    const CW: u16 = 0x037f;
    let two_over_pi = Extended80::from_bits(0xa2f9_836e_4e44_152a, 0x3ffe);
    let pi_half = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3fff);
    let scaled = calculate(Arithmetic::Multiply, x, two_over_pi, CW)?.value;
    let q_ext = frndint(scaled, CW)?.value;
    let q = match split(q_ext)? {
        (_, 0, 0) => 0i64,
        (q_neg, q_exp, q_sig) => {
            let mag = (q_sig >> (63 - (q_exp - 16383))) as i64;
            if q_neg { -mag } else { mag }
        }
    };
    let r = if q == 0 {
        x
    } else {
        let q_pi_half = calculate(Arithmetic::Multiply, q_ext, pi_half, CW)?.value;
        calculate(Arithmetic::Subtract, x, q_pi_half, CW)?.value
    };
    let r2 = calculate(Arithmetic::Multiply, r, r, CW)?.value;
    let mut sin_term = r;
    let mut sin_acc = r;
    let mut cos_term = one;
    let mut cos_acc = one;
    for k in 1..=10i32 {
        let c_div = calculate(Arithmetic::Multiply, int_to_ext80(2 * k - 1), int_to_ext80(2 * k), CW)?.value;
        cos_term = calculate(Arithmetic::Divide, calculate(Arithmetic::Multiply, cos_term, r2, CW)?.value, c_div, CW)?.value;
        cos_term.sign_exponent ^= 0x8000;
        cos_acc = calculate(Arithmetic::Add, cos_acc, cos_term, CW)?.value;

        let s_div = calculate(Arithmetic::Multiply, int_to_ext80(2 * k), int_to_ext80(2 * k + 1), CW)?.value;
        sin_term = calculate(Arithmetic::Divide, calculate(Arithmetic::Multiply, sin_term, r2, CW)?.value, s_div, CW)?.value;
        sin_term.sign_exponent ^= 0x8000;
        sin_acc = calculate(Arithmetic::Add, sin_acc, sin_term, CW)?.value;
    }
    let quadrant = q.rem_euclid(4);
    let (mut val, negate) = match (cos, quadrant) {
        (false, 0) | (true, 3) => (sin_acc, false),
        (false, 1) | (true, 0) => (cos_acc, false),
        (false, 2) | (true, 1) => (sin_acc, true),
        _ => (cos_acc, true),
    };
    if negate && val.significand != 0 {
        val.sign_exponent ^= 0x8000;
    }
    let mut result = calculate(Arithmetic::Multiply, val, one, control)?;
    result.inexact = true;
    Ok(result)
}

fn atan_series(x: Extended80, control: u16) -> Result<Computed, MathError> {
    const CW: u16 = 0x037f;
    let mut term = x;
    let mut acc = x;
    let x2 = calculate(Arithmetic::Multiply, x, x, CW)?.value;
    for n in 1..=28i32 {
        term = calculate(Arithmetic::Multiply, term, x2, CW)?.value;
        let part = calculate(Arithmetic::Divide, term, int_to_ext80(2 * n + 1), CW)?.value;
        acc = if n & 1 != 0 {
            calculate(Arithmetic::Subtract, acc, part, CW)?.value
        } else {
            calculate(Arithmetic::Add, acc, part, CW)?.value
        };
    }
    let mut result = calculate(Arithmetic::Multiply, acc, Extended80::from_bits(1u64 << 63, 0x3fff), control)?;
    result.inexact = x.significand != 0;
    Ok(result)
}

fn atan_positive(x: Extended80, control: u16) -> Result<Computed, MathError> {
    const CW: u16 = 0x037f;
    let one = Extended80::from_bits(1u64 << 63, 0x3fff);
    let half = Extended80::from_bits(1u64 << 63, 0x3ffe);
    let pi_half = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3fff);
    let pi_quarter = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3ffe);
    let mut z = x;
    let mut above_one = false;
    if compare(z, one)? == Ordering::Greater {
        z = calculate(Arithmetic::Divide, one, z, CW)?.value;
        above_one = true;
    }
    let local = if compare(z, half)? == Ordering::Greater {
        let numerator = calculate(Arithmetic::Subtract, z, one, CW)?.value;
        let denominator = calculate(Arithmetic::Add, z, one, CW)?.value;
        let reduced = calculate(Arithmetic::Divide, numerator, denominator, CW)?.value;
        calculate(Arithmetic::Add, pi_quarter, atan_series(reduced, CW)?.value, CW)?
    } else {
        atan_series(z, CW)?
    };
    let angle = if above_one {
        calculate(Arithmetic::Subtract, pi_half, local.value, control)?
    } else {
        calculate(Arithmetic::Add, local.value, Extended80::from_bits(0, 0), control)?
    };
    Ok(Computed { inexact: true, ..angle })
}

/// Compute FPTAN for finite inputs supported by the sine/cosine reducer.
pub fn fptan(x: Extended80, control: u16) -> Result<Computed, MathError> {
    let sin = sin_cos(x, false, control)?;
    let cos = sin_cos(x, true, control)?;
    if cos.value.significand == 0 {
        return Err(MathError::Unsupported);
    }
    let mut result = calculate(Arithmetic::Divide, sin.value, cos.value, control)?;
    result.inexact |= sin.inexact || cos.inexact;
    Ok(result)
}

/// Compute atan2(ST(1), ST(0)) for FPATAN, restricted to finite normalized operands.
pub fn fpatan(y: Extended80, x: Extended80, control: u16) -> Result<Computed, MathError> {
    if (control & 0x0300) == 0x0100 {
        return Err(MathError::Unsupported);
    }
    let (y_negative, _, y_sig) = split(y)?;
    let (x_negative, _, x_sig) = split(x)?;
    let pi_half = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3fff);
    let pi = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x4000);
    if y_sig == 0 {
        if x_sig == 0 && x_negative || x_negative {
            return Ok(Computed { value: Extended80::from_bits(pi.significand, pi.sign_exponent | if y_negative { 0x8000 } else { 0 }), inexact: true, rounded_up: false, zero_divide: false });
        }
        return Ok(signed_zero(y_negative));
    }
    if x_sig == 0 {
        return Ok(Computed { value: Extended80::from_bits(pi_half.significand, pi_half.sign_exponent | if y_negative { 0x8000 } else { 0 }), inexact: true, rounded_up: false, zero_divide: false });
    }
    let y_abs = Extended80::from_bits(y.significand, y.sign_exponent & 0x7fff);
    let x_abs = Extended80::from_bits(x.significand, x.sign_exponent & 0x7fff);
    let ratio = calculate(Arithmetic::Divide, y_abs, x_abs, 0x037f)?.value;
    let alpha = atan_positive(ratio, 0x037f)?.value;
    let value = if x_negative {
        if y_negative {
            calculate(Arithmetic::Subtract, alpha, pi, control)?.value
        } else {
            calculate(Arithmetic::Subtract, pi, alpha, control)?.value
        }
    } else if y_negative {
        Extended80::from_bits(alpha.significand, alpha.sign_exponent | 0x8000)
    } else {
        alpha
    };
    Ok(Computed { value, inexact: true, rounded_up: false, zero_divide: false })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remainder {
    pub value: Extended80,
    pub quotient_low3: u8,
    pub incomplete: bool,
}

/// Compute FPREM (`ieee = false`) or FPREM1 (`ieee = true`) using exact integer
/// significand reduction without host floating-point arithmetic.
pub fn fprem(dividend: Extended80, divisor: Extended80, ieee: bool) -> Result<Remainder, MathError> {
    if is_signaling_or_invalid_special(dividend) || is_signaling_or_invalid_special(divisor) {
        return Err(MathError::InvalidOperation);
    }
    let x_exp = dividend.sign_exponent & 0x7fff;
    let y_exp = divisor.sign_exponent & 0x7fff;
    if (x_exp == 0 && dividend.significand != 0) || (y_exp == 0 && divisor.significand != 0) {
        return Err(MathError::Denormal);
    }
    if (x_exp == 0x7fff && is_infinity(dividend).is_none())
        || (y_exp == 0x7fff && is_infinity(divisor).is_none())
    {
        return Err(MathError::Unsupported);
    }
    if is_infinity(dividend).is_some() || (y_exp == 0 && divisor.significand == 0) {
        return Err(MathError::InvalidOperation);
    }
    if (x_exp == 0 && dividend.significand == 0) || is_infinity(divisor).is_some() {
        return Ok(Remainder { value: dividend, quotient_low3: 0, incomplete: false });
    }
    let (s_x, e_x, m_x) = split(dividend)?;
    let (_s_y, e_y, m_y) = split(divisor)?;
    let diff = e_x - e_y;
    if diff < 0 {
        if !ieee || diff < -1 || (diff == -1 && m_x <= m_y) {
            return Ok(Remainder { value: dividend, quotient_low3: 0, incomplete: false });
        }
        let r = ((u128::from(m_y) << 1) - u128::from(m_x)) as u64;
        let lz = r.leading_zeros();
        let computed = finish(!s_x, (e_y - 1) - lz as i32, r << lz, false, false, false, 0, 0)?;
        return Ok(Remainder { value: computed.value, quotient_low3: 1, incomplete: false });
    }
    let div = u128::from(m_y);
    let mut rem = u128::from(m_x);
    if diff >= 64 {
        if rem >= div {
            rem -= div;
        }
        for _ in 0..63 {
            rem <<= 1;
            if rem >= div {
                rem -= div;
            }
        }
        if rem == 0 {
            return Ok(Remainder {
                value: signed_zero(s_x).value,
                quotient_low3: 0,
                incomplete: true,
            });
        }
        let r = rem as u64;
        let lz = r.leading_zeros();
        let computed = finish(s_x, (e_x - 63) - lz as i32, r << lz, false, false, false, 0, 0)?;
        return Ok(Remainder { value: computed.value, quotient_low3: 0, incomplete: true });
    }
    let mut q_low = 0u8;
    if rem >= div {
        rem -= div;
        q_low = 1;
    }
    for _ in 0..diff {
        rem <<= 1;
        q_low = (q_low << 1) & 7;
        if rem >= div {
            rem -= div;
            q_low |= 1;
        }
    }
    let mut neg_res = s_x;
    if ieee && rem != 0 {
        let twice = rem << 1;
        if twice > div || (twice == div && (q_low & 1) != 0) {
            rem = div - rem;
            q_low = (q_low + 1) & 7;
            neg_res = !neg_res;
        }
    }
    if rem == 0 {
        return Ok(Remainder {
            value: signed_zero(s_x).value,
            quotient_low3: q_low,
            incomplete: false,
        });
    }
    let r = rem as u64;
    let lz = r.leading_zeros();
    let computed = finish(neg_res, e_y - lz as i32, r << lz, false, false, false, 0, 0)?;
    Ok(Remainder { value: computed.value, quotient_low3: q_low, incomplete: false })
}
#[cfg(test)]
mod tests {
    use super::*;
    const ONE: Extended80 = Extended80::from_bits(1u64 << 63, 0x3fff);
    const TWO: Extended80 = Extended80::from_bits(1u64 << 63, 0x4000);
    const ZERO: Extended80 = Extended80::from_bits(0, 0);
    const CW: u16 = 0x037f;

    #[test]
    fn finite_add_subtract_and_cancellation() {
        let r = calculate(Arithmetic::Add, ONE, ONE, CW).unwrap();
        assert_eq!(r.value, TWO);
        assert!(!r.inexact);
        assert_eq!(calculate(Arithmetic::Subtract, TWO, ONE, CW).unwrap().value, ONE);
        assert_eq!(calculate(Arithmetic::Subtract, ONE, TWO, CW).unwrap().value,
            Extended80::from_bits(1u64 << 63, 0xbfff));
        assert_eq!(calculate(Arithmetic::ReverseSubtract, ONE, TWO, CW).unwrap().value, ONE);
        assert_eq!(calculate(Arithmetic::Subtract, ONE, ONE, CW).unwrap().value, ZERO);
    }

    #[test]
    fn multiplication_uses_full_128_bit_product() {
        let half_again = Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff);
        assert_eq!(calculate(Arithmetic::Multiply, half_again, half_again, CW).unwrap().value,
            Extended80::from_bits(0x9000_0000_0000_0000, 0x4000));
        assert_eq!(calculate(Arithmetic::Multiply, ONE, TWO, CW).unwrap().value, TWO);
        assert_eq!(calculate(Arithmetic::Multiply,
                   Extended80::from_bits(0, 0x8000), ONE, CW).unwrap().value,
                   Extended80::from_bits(0, 0x8000));
    }

    #[test]
    fn guard_round_sticky_ties_nearest_even() {
        let ulp = Extended80::from_bits(1u64 << 63, 0x3fff - 63);
        let half_ulp = Extended80::from_bits(1u64 << 63, 0x3fff - 64);
        assert_eq!(calculate(Arithmetic::Add, ONE, ulp, CW).unwrap().value.significand,
                   (1u64 << 63) + 1);
        let tie = calculate(Arithmetic::Add, ONE, half_ulp, CW).unwrap();
        assert_eq!(tie.value, ONE);
        assert!(tie.inexact);
        assert!(!tie.rounded_up);
        let minus_tiny = calculate(Arithmetic::Subtract, ONE,
            Extended80::from_bits(1u64 << 63, 0x3fff - 100), CW).unwrap();
        assert_eq!(minus_tiny.value, ONE);
        assert!(minus_tiny.inexact);
        assert!(minus_tiny.rounded_up);
    }


    #[test]
    fn integer_long_division_rounds_nearest_even() {
        let three = Extended80::from_bits(0xc000_0000_0000_0000, 0x4000);
        let half = Extended80::from_bits(1u64 << 63, 0x3ffe);
        assert_eq!(calculate(Arithmetic::Divide, three, TWO, CW).unwrap().value,
                   Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff));
        assert_eq!(calculate(Arithmetic::ReverseDivide, TWO, three, CW).unwrap().value,
                   Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff));
        let third = calculate(Arithmetic::Divide, ONE, three, CW).unwrap();
        assert_eq!(third.value, Extended80::from_bits(0xaaaaaaaaaaaaaaab, 0x3ffd));
        assert!(third.inexact && third.rounded_up);
        let negative_third = calculate(Arithmetic::Divide,
             Extended80::from_bits(ONE.significand, 0xbfff), three, CW).unwrap();
        assert_eq!(negative_third.value,
             Extended80::from_bits(0xaaaaaaaaaaaaaaab, 0xbffd));
        assert_eq!(calculate(Arithmetic::Divide, ZERO, TWO, CW).unwrap().value, ZERO);
        let pos_inf = Extended80::from_bits(1u64 << 63, 0x7fff);
        let neg_inf = Extended80::from_bits(1u64 << 63, 0xffff);
        assert_eq!(calculate(Arithmetic::Divide, ONE, ZERO, CW),
                   Ok(Computed { value: pos_inf, inexact: false, rounded_up: false, zero_divide: true }));
        assert_eq!(calculate(Arithmetic::Divide, ONE, Extended80::from_bits(0, 0x8000), CW),
                   Ok(Computed { value: neg_inf, inexact: false, rounded_up: false, zero_divide: true }));
        assert_eq!(calculate(Arithmetic::Divide, ZERO, ZERO, CW),
                   Err(MathError::InvalidOperation));
        assert_eq!(calculate(Arithmetic::Divide, half, TWO, CW).unwrap().value,
                   Extended80::from_bits(1u64 << 63, 0x3ffd));
    }

    #[test]
    fn ordered_compare_handles_exponent_sign_and_signed_zero() {
        let neg = Extended80::from_bits(ONE.significand, 0xbfff);
        let minus_zero = Extended80::from_bits(0, 0x8000);
        assert_eq!(compare(ONE, ONE), Ok(Ordering::Equal));
        assert_eq!(compare(ZERO, minus_zero), Ok(Ordering::Equal));
        assert_eq!(compare(neg, ZERO), Ok(Ordering::Less));
        assert_eq!(compare(ZERO, neg), Ok(Ordering::Greater));
        assert_eq!(compare(ONE, TWO), Ok(Ordering::Less));
        assert_eq!(compare(neg, TWO), Ok(Ordering::Less));
        assert_eq!(compare(neg, Extended80::from_bits(TWO.significand, 0xc000)),
                   Ok(Ordering::Greater));
        assert_eq!(compare(ONE, Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff)),
                   Ok(Ordering::Less));
        let pos_inf = Extended80::from_bits(1u64 << 63, 0x7fff);
        let neg_inf = Extended80::from_bits(1u64 << 63, 0xffff);
        assert_eq!(compare(pos_inf, pos_inf), Ok(Ordering::Equal));
        assert_eq!(compare(neg_inf, neg_inf), Ok(Ordering::Equal));
        assert_eq!(compare(pos_inf, neg_inf), Ok(Ordering::Greater));
        assert_eq!(compare(neg_inf, pos_inf), Ok(Ordering::Less));
        assert_eq!(compare(ONE, pos_inf), Ok(Ordering::Less));
        assert_eq!(compare(neg_inf, ONE), Ok(Ordering::Less));
        assert_eq!(compare(ONE, Extended80::from_bits(0xc000_0000_0000_0000, 0x7fff)),
                   Err(MathError::InvalidOperation));
    }

    #[test]
    fn unsupported_cases_cannot_fabricate_results() {
        assert_eq!(calculate(Arithmetic::Add, ONE, ONE, 0x017f),
                   Err(MathError::Unsupported)); // reserved precision control PC=01
        let third_53 = calculate(Arithmetic::Divide, ONE, Extended80::from_bits(3u64 << 62, 0x4000), 0x027f).unwrap();
        assert_eq!(third_53.value.significand & ((1u64 << 11) - 1), 0);
        // Directed rounding modes (down/up/truncate) round 1/3 and -1/3 deterministically.
        let three = Extended80::from_bits(3u64 << 62, 0x4000);
        let third_trunc = calculate(Arithmetic::Divide, ONE, three, 0x0f7f).unwrap();
        let third_up = calculate(Arithmetic::Divide, ONE, three, 0x0b7f).unwrap();
        let third_down = calculate(Arithmetic::Divide, ONE, three, 0x077f).unwrap();
        assert_eq!(third_trunc.value.significand, third_down.value.significand);
        assert_eq!(third_up.value.significand, third_trunc.value.significand + 1);
        let neg_one = Extended80::from_bits(1u64 << 63, 0xbfff);
        let neg_third_trunc = calculate(Arithmetic::Divide, neg_one, three, 0x0f7f).unwrap();
        let neg_third_down = calculate(Arithmetic::Divide, neg_one, three, 0x077f).unwrap();
        assert_eq!(neg_third_down.value.significand, neg_third_trunc.value.significand + 1);
        assert!(matches!(calculate(Arithmetic::Multiply,
                   Extended80::from_bits(1u64 << 63, 1),
                   Extended80::from_bits(1u64 << 63, 0x3ffe), CW),
                   Err(MathError::Underflow { .. }))); // underflow
    }

    #[test]
    fn infinity_and_qnan_arithmetic_follow_ieee_rules() {
        let pos_inf = Extended80::from_bits(1u64 << 63, 0x7fff);
        let neg_inf = Extended80::from_bits(1u64 << 63, 0xffff);
        let neg_two = Extended80::from_bits(1u64 << 63, 0xc000);
        let neg_zero = Extended80::from_bits(0, 0x8000);
        let qnan_lo = Extended80::from_bits(0xc000_0000_0000_0001, 0x7fff);
        let qnan_hi = Extended80::from_bits(0xc000_0000_0000_0005, 0xffff);
        let snan = Extended80::from_bits(0x8000_0000_0000_0002, 0x7fff);

        assert_eq!(calculate(Arithmetic::Add, ONE, pos_inf, CW), Ok(exact(pos_inf)));
        assert_eq!(calculate(Arithmetic::Multiply, pos_inf, neg_two, CW), Ok(exact(neg_inf)));
        assert_eq!(calculate(Arithmetic::Divide, ONE, neg_inf, CW), Ok(exact(neg_zero)));
        assert_eq!(calculate(Arithmetic::Divide, pos_inf, ZERO, CW), Ok(exact(pos_inf)));
        assert_eq!(calculate(Arithmetic::Multiply, pos_inf, ZERO, CW), Err(MathError::InvalidOperation));
        assert_eq!(calculate(Arithmetic::Subtract, pos_inf, pos_inf, CW), Err(MathError::InvalidOperation));
        assert_eq!(calculate(Arithmetic::Divide, pos_inf, neg_inf, CW), Err(MathError::InvalidOperation));
        assert_eq!(calculate(Arithmetic::Add, qnan_lo, ONE, CW), Ok(exact(qnan_lo)));
        assert_eq!(calculate(Arithmetic::Add, qnan_lo, qnan_hi, CW), Ok(exact(qnan_hi)));
        assert_eq!(calculate(Arithmetic::Add, qnan_lo, qnan_lo, CW), Ok(exact(qnan_lo)));
        assert_eq!(masked_invalid_nan(pos_inf, ZERO), QNAN_INDEFINITE);
        assert_eq!(masked_invalid_nan(snan, qnan_lo), Extended80::from_bits(0xc000_0000_0000_0002, 0x7fff));
        assert_eq!(fsqrt(pos_inf, CW), Ok(exact(pos_inf)));
        assert_eq!(fsqrt(neg_inf, CW), Err(MathError::InvalidOperation));
        assert_eq!(fsqrt(qnan_lo, CW), Ok(exact(qnan_lo)));
        assert_eq!(frndint(pos_inf, CW), Ok(exact(pos_inf)));
        assert_eq!(frndint(neg_inf, CW), Ok(exact(neg_inf)));
        assert_eq!(frndint(qnan_lo, CW), Ok(exact(qnan_lo)));
    }
    #[test]
    fn fyl2x_exact_power_of_two_cases() {
        let three = Extended80::from_bits(0xc000_0000_0000_0000, 0x4000);
        assert_eq!(fyl2x(three, TWO, CW).unwrap().value, three);
        assert_eq!(fyl2x(TWO, ONE, CW).unwrap().value, ZERO);
    }

    #[test]
    fn fscale_uses_truncated_exponent() {
        let one_and_half = Extended80::from_bits(0xc000_0000_0000_0000, 0x3fff);
        let minus_two = Extended80::from_bits(ONE.significand, 0xc000);
        assert_eq!(fscale(one_and_half, TWO, CW).unwrap().value,
                   Extended80::from_bits(one_and_half.significand, 0x4001));
        assert_eq!(fscale(one_and_half, minus_two, CW).unwrap().value,
                   Extended80::from_bits(one_and_half.significand, 0x3ffd));
    }

    #[test]
    fn fsqrt_exact_values() {
        let four = Extended80::from_bits(ONE.significand, 0x4001);
        assert_eq!(fsqrt(four, CW).unwrap().value, TWO);
        assert_eq!(fsqrt(ZERO, CW).unwrap().value, ZERO);
    }

    #[test]
    fn sin_cos_zero_are_exact() {
        assert_eq!(sin_cos(ZERO, false, CW).unwrap().value, ZERO);
        assert_eq!(sin_cos(ZERO, true, CW).unwrap().value, ONE);
    }
}
#[test]
fn finish_with_drop_bits_64_does_not_overflow_shift() {
    let res = finish(false, 0x3fff, 1u64 << 63, true, false, false, 64, 0);
    assert!(res.is_ok());

}

#[cfg(test)]
mod added_trig_tests {
    use super::*;
    const CW: u16 = 0x037f;
    const ONE: Extended80 = Extended80::from_bits(1u64 << 63, 0x3fff);
    const ZERO: Extended80 = Extended80::from_bits(0, 0);
    const PI_HALF: Extended80 = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3fff);
    const PI_QUARTER: Extended80 = Extended80::from_bits(0xc90f_daa2_2168_c235, 0x3ffe);
    #[test]
    fn fptan_zero_is_exact_and_fpatan_covers_axes_and_quadrants() {
        let tangent = fptan(ZERO, CW).unwrap();
        assert_eq!(tangent.value, ZERO);
        assert!(!tangent.inexact);
        assert_eq!(fpatan(ONE, ONE, CW).unwrap().value, PI_QUARTER);
        assert_eq!(fpatan(ONE, ZERO, CW).unwrap().value, PI_HALF);
        assert_eq!(fpatan(ZERO, Extended80::from_bits(0, 0x8000), CW).unwrap().value,
                   Extended80::from_bits(0xc90f_daa2_2168_c235, 0x4000));
        let negative_quadrant = fpatan(
            Extended80::from_bits(ONE.significand, ONE.sign_exponent | 0x8000),
            Extended80::from_bits(ONE.significand, ONE.sign_exponent | 0x8000), CW).unwrap();
        assert!(negative_quadrant.value.sign_exponent & 0x8000 != 0);
    }
}