//! Exact bit-level IEEE binary32/binary64 to x87 80-bit conversion, and
//! finite x87 to IEEE conversion using the x87 rounding control.
//! No host floating-point values are used. Signalling NaNs deliberately
//! remain unsupported.
use super::Extended80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionError { UnsupportedSpecial, UnsupportedRounding, OutOfRange }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Narrowed {
    pub bits: u64,
    pub inexact: bool,
    pub underflow: bool,
    pub overflow: bool,
    pub rounded_up: bool,
}
fn widen(bits: u64, fractional: u32, exponent_bits: u32, bias: i32)
    -> Result<Extended80, ConversionError> {
    let exponent_mask=(1u64<<exponent_bits)-1;
    let fraction_mask=(1u64<<fractional)-1;
    let sign=((bits>>(fractional+exponent_bits))&1)as u16;
    let exp=(bits>>fractional)&exponent_mask;
    let fraction=bits&fraction_mask;
    let signbit=sign<<15;
    if exp==exponent_mask {
        if fraction==0 {
            return Ok(Extended80::from_bits(1u64<<63,signbit|0x7fff));
        }
        if fraction&(1u64<<(fractional-1))!=0 {
            return Ok(Extended80::from_bits((1u64<<63)|(fraction<<(63-fractional)),signbit|0x7fff));
        }
        return Err(ConversionError::UnsupportedSpecial);
    }
    if exp==0&&fraction==0 {return Ok(Extended80::from_bits(0,signbit));}
    let(mut significand,mut e)=if exp==0{
        (fraction<<(63-fractional),1-bias)
    }else{
        ((fraction|(1u64<<fractional))<<(63-fractional),exp as i32-bias)
    };
    if exp==0 {
        while significand&(1u64<<63)==0 {significand<<=1;e-=1;}
    }
    Ok(Extended80::from_bits(significand,signbit|((e+16383)as u16)))
}
pub fn from_f32_bits(bits:u32)->Result<Extended80,ConversionError>{
    widen(u64::from(bits),23,8,127)
}
pub fn from_f64_bits(bits:u64)->Result<Extended80,ConversionError>{
    widen(bits,52,11,1023)
}
pub fn from_i32(value:i32)->Extended80{from_i64(i64::from(value))}
pub fn from_i64(value:i64)->Extended80{
    if value==0{return Extended80::default();}
    let negative=value<0;
    let mag=value.unsigned_abs();
    let lz=mag.leading_zeros() as u16;
    let significand=mag<<lz;
    let exp=16383+(63-lz);
    Extended80::from_bits(significand,exp|if negative{0x8000}else{0})
}

/// Load 18 packed decimal digits exactly. Invalid nibbles stay unsupported;
/// sign-byte padding is ignored and negative zero is preserved.
pub fn from_bcd80(bytes:[u8;10])->Result<Extended80,()> {
    let mut magnitude=0i64;
    for byte in bytes[..9].iter().rev(){
        let (high,low)=(byte>>4,byte&15);
        if high>9||low>9{return Err(());}
        magnitude=magnitude*100+i64::from(high)*10+i64::from(low);
    }
    let mut value=from_i64(magnitude);
    if bytes[9]&0x80!=0{value.sign_exponent|=0x8000;}
    Ok(value)
}

/// Convert a finite normalized x87 value to 18-digit packed BCD (FBSTP).
pub fn to_bcd80(value:Extended80,control:u16)->Result<([u8;10],bool,bool),()>{
    let rounded=super::math::frndint(value,control).map_err(|_|())?;
    let sign_bit=rounded.value.sign_exponent&0x8000!=0;
    let exp=i32::from(rounded.value.sign_exponent&0x7fff);
    let mut bytes=[0u8;10];
    if exp==0&&rounded.value.significand==0 {
        bytes[9]=if sign_bit{0x80}else{0};
        return Ok((bytes,rounded.inexact,rounded.rounded_up));
    }
    let unbiased=exp-16383;
    if !(0..60).contains(&unbiased) { return Err(()); }
    let mut mag=rounded.value.significand>>(63-unbiased);
    if mag>999_999_999_999_999_999 { return Err(()); }
    for slot in &mut bytes[..9] {
        let low=(mag%10) as u8;
        mag/=10;
        let high=(mag%10) as u8;
        mag/=10;
        *slot=(high<<4)|low;
    }
    bytes[9]=if sign_bit{0x80}else{0};
    Ok((bytes,rounded.inexact,rounded.rounded_up))
}

/// Convert a finite normalized x87 value to a signed 64-bit integer (FISTP m64).
pub fn to_i64(value:Extended80,control:u16)->Result<(i64,bool,bool),()>{
    let rounded=super::math::frndint(value,control).map_err(|_|())?;
    let sign_bit=rounded.value.sign_exponent&0x8000!=0;
    let exp=i32::from(rounded.value.sign_exponent&0x7fff);
    if exp==0&&rounded.value.significand==0 {
        return Ok((0,rounded.inexact,rounded.rounded_up));
    }
    let unbiased=exp-16383;
    if !(0..=63).contains(&unbiased) { return Err(()); }
    let val=if unbiased==63 {
        if sign_bit&&rounded.value.significand==(1u64<<63) { i64::MIN } else { return Err(()); }
    } else {
        let mag=rounded.value.significand>>(63-unbiased);
        if sign_bit { -(mag as i64) } else { mag as i64 }
    };
    Ok((val,rounded.inexact,rounded.rounded_up))
}

fn round_narrow(significand:u64,shift:u32,negative:bool,rc:u16)->(u64,bool,bool){
    if shift==0{return (significand,false,false);}
    if shift<64 {
        let base=significand>>shift;
        let lost=significand&((1u64<<shift)-1);
        let half=1u64<<(shift-1);
        let inexact=lost!=0;
        let up=match rc&3{
            0=>lost>half||(lost==half&&base&1!=0),
            1=>negative&&inexact,
            2=>!negative&&inexact,
            _=>false,
        };
        return (base+u64::from(up),inexact,up);
    }
    let inexact=significand!=0;
    let up=match rc&3{
        0=>shift==64&&significand>(1u64<<63),
        1=>negative&&inexact,
        2=>!negative&&inexact,
        _=>false,
    };
    (u64::from(up),inexact,up)
}

/// Masked overflow returns signed infinity or signed maximum finite,
/// according to RC. Unmasked overflow is handled by the instruction layer.
fn narrow_overflow(sign:u64,fractional:u32,all_exp:u64,negative:bool,control:u16)
    ->Result<Narrowed,ConversionError>{
    if control&0x0008==0 {return Err(ConversionError::OutOfRange);}
    let infinity=match (control>>10)&3 {
        0=>true,
        1=>negative,
        2=>!negative,
        _=>false,
    };
    let bits=if infinity {
        sign|(all_exp<<fractional)
    }else{
        sign|((all_exp-1)<<fractional)|((1u64<<fractional)-1)
    };
    Ok(Narrowed{bits,inexact:true,underflow:false,overflow:true,rounded_up:infinity})
}

fn narrow(value:Extended80,fractional:u32,exponent_bits:u32,bias:i32,control:u16)
    ->Result<Narrowed,ConversionError>{
    let negative=value.sign_exponent&0x8000!=0;
    let sign=u64::from(negative)<<(fractional+exponent_bits);
    let exp=u32::from(value.sign_exponent&0x7fff);
    let all_exp=(1u64<<exponent_bits)-1;
    if exp==0&&value.significand==0 {
        return Ok(Narrowed{bits:sign,inexact:false,underflow:false,overflow:false,rounded_up:false});
    }
    if exp==0x7fff {
        if value.significand==1u64<<63 {
            return Ok(Narrowed{bits:sign|(all_exp<<fractional),inexact:false,underflow:false,overflow:false,rounded_up:false});
        }
        if value.significand&(3u64<<62)==(3u64<<62) {
            let frac=(value.significand>>(63-fractional))&((1u64<<fractional)-1);
            return Ok(Narrowed{bits:sign|(all_exp<<fractional)|frac,inexact:false,underflow:false,overflow:false,rounded_up:false});
        }
        return Err(ConversionError::UnsupportedSpecial);
    }
    if exp==0||value.significand&(1u64<<63)==0{
        return Err(ConversionError::UnsupportedSpecial);
    }
    let mut e=exp as i32-16383;
    let min_e=1-bias;
    let max_e=((1<<exponent_bits)-2)as i32-bias;
    if e>max_e{return narrow_overflow(sign,fractional,all_exp,negative,control);}
    let shift=(63-fractional)+(min_e-e).max(0)as u32;
    let rc=(control>>10)&3;
    let(mut significand,inexact,rounded_up)=round_narrow(value.significand,shift,negative,rc);
    let exp_field;
    let fraction_mask=(1u64<<fractional)-1;
    if e<min_e {
        if significand>=1u64<<fractional{
            // A subnormal rounded up to the smallest normal.
            exp_field=1;
            significand=0;
        }else{
            exp_field=0;
        }
    }else{
        if significand>=1u64<<(fractional+1){significand>>=1;e+=1;}
        if e>max_e{return narrow_overflow(sign,fractional,all_exp,negative,control);}
        exp_field=(e+bias)as u64;
    }
    Ok(Narrowed{
        bits:sign|(exp_field<<fractional)|(significand&fraction_mask),
        inexact,
        underflow:inexact&&exp_field==0,
        overflow:false,
        rounded_up,
    })
}
pub fn to_f32_bits(value:Extended80,control:u16)->Result<Narrowed,ConversionError>{
    narrow(value,23,8,127,control)
}
pub fn to_f64_bits(value:Extended80,control:u16)->Result<Narrowed,ConversionError>{
    narrow(value,52,11,1023,control)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn ieee_exact_normals_and_signed_zero(){
        for bits in [0u32,0x80000000,0x3f800000,0xbfc00000,0x40800000,
                     0x00000001,0x007fffff,0x7f7fffff,0x7f800000,0xff800000]{
            let ext=from_f32_bits(bits).unwrap();
            assert_eq!(to_f32_bits(ext,0x037f).unwrap().bits as u32,bits,"{bits:08x}");
        }
        for bits in [0u64,1u64<<63,0x3ff0000000000000,0xbff8000000000000,
                     0x0000000000000001,0x000fffffffffffff,0x7fefffffffffffff,
                     0x7ff0000000000000,0xfff0000000000000]{
            let ext=from_f64_bits(bits).unwrap();
            assert_eq!(to_f64_bits(ext,0x037f).unwrap().bits,bits,"{bits:016x}");
        }
    }
    #[test]
    fn ieee_narrow_rounds_ties_to_even(){
        // Exactly halfway between 1.0 and next binary32 value rounds to even 1.0.
        let half=Extended80::from_bits((1u64<<63)+(1u64<<39),0x3fff);
        let r=to_f32_bits(half,0x037f).unwrap();
        assert_eq!(r.bits,0x3f800000);assert!(r.inexact);
        let more=Extended80::from_bits((1u64<<63)+(1u64<<39)+1,0x3fff);
        assert_eq!(to_f32_bits(more,0x037f).unwrap().bits,0x3f800001);
        // Round a slightly smaller-magnitude negative value to -1.
        assert_eq!(to_f32_bits(Extended80::from_bits(half.significand,0xbfff),0x037f).unwrap().bits,0xbf800000);
    }
    #[test]
    fn ieee_rounding_carry_overflows_only_when_exponent_exceeds_range(){
        for (f, max_exp, inf, max) in [
            (to_f32_bits as fn(Extended80,u16)->Result<Narrowed,ConversionError>,
             127,0x7f80_0000u64,0x7f7f_ffffu64),
            (to_f64_bits,1023,0x7ff0_0000_0000_0000,0x7fef_ffff_ffff_ffff),
        ]{
            let value=Extended80::from_bits(u64::MAX,0x3fff+max_exp);
            let rounded=f(value,0x037f).unwrap();
            assert_eq!(rounded.bits,inf);
            assert!(rounded.overflow&&rounded.inexact&&rounded.rounded_up);
            let truncated=f(value,0x0f7f).unwrap();
            assert_eq!(truncated.bits,max);
            assert!(!truncated.overflow&&truncated.inexact&&!truncated.rounded_up);
            assert_eq!(f(value,0x0377),Err(ConversionError::OutOfRange));
        }
    }
    #[test]
    fn ieee_special_values_do_not_fabricate_nan_semantics(){
        assert_eq!(from_f32_bits(0x7fc0_0000),
                   Ok(Extended80::from_bits(0xc000_0000_0000_0000,0x7fff)));
        assert_eq!(from_f32_bits(0xffc0_0000),
                   Ok(Extended80::from_bits(0xc000_0000_0000_0000,0xffff)));
        assert_eq!(from_f32_bits(0x7fc0_0001),
                   Ok(Extended80::from_bits(0xc000_0100_0000_0000,0x7fff)));
        assert_eq!(from_f64_bits(0xfff8_0000_0000_0000),
                   Ok(Extended80::from_bits(0xc000_0000_0000_0000,0xffff)));
        let qnan=to_f32_bits(Extended80::from_bits(0xc000_0000_0000_0001,0x7fff),0x037f).unwrap();
        assert_eq!(qnan.bits,0x7fc0_0000);
        assert!(!qnan.inexact&&!qnan.underflow&&!qnan.overflow&&!qnan.rounded_up);
        let qnan64=to_f64_bits(Extended80::from_bits(0xc000_0000_0000_0000,0xffff),0x037f).unwrap();
        assert_eq!(qnan64.bits,0xfff8_0000_0000_0000);
        assert!(!qnan64.inexact&&!qnan64.underflow&&!qnan64.overflow&&!qnan64.rounded_up);
        assert_eq!(from_f32_bits(0x7f80_0001),Err(ConversionError::UnsupportedSpecial));
        assert_eq!(from_f64_bits(0x7ff0_0000_0000_0001),Err(ConversionError::UnsupportedSpecial));
        assert_eq!(to_f32_bits(Extended80::from_bits(0x8000_0000_0000_0001,0x7fff),0x037f),
                   Err(ConversionError::UnsupportedSpecial));
        // Non-default rounding modes (down/up/toward-zero) narrow deterministically.
        let one_plus=Extended80::from_bits((1u64<<63)+1,0x3fff);
        assert_eq!(to_f32_bits(one_plus,0x0f7f).unwrap().bits,0x3f800000); // truncate
        assert_eq!(to_f32_bits(one_plus,0x0b7f).unwrap().bits,0x3f800001); // round up (+inf)
        assert_eq!(to_f32_bits(one_plus,0x077f).unwrap().bits,0x3f800000); // round down (-inf)
        let neg_one_plus=Extended80::from_bits((1u64<<63)+1,0xbfff);
        assert_eq!(to_f32_bits(neg_one_plus,0x0f7f).unwrap().bits,0xbf800000); // truncate
        assert_eq!(to_f32_bits(neg_one_plus,0x0b7f).unwrap().bits,0xbf800000); // round up (+inf)
        assert_eq!(to_f32_bits(neg_one_plus,0x077f).unwrap().bits,0xbf800001); // round down (-inf)
    }
}
