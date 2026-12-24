//! Encoded RGB arithmetic shared by native presentation and particle callers.
//! Original661190 and661020 use x87 before clamping and truncating bytes.
//! Their float arguments are already narrowed by the caller. Native controls:
//! tools/spatial_oracle/tmp_preview.json.

use super::native_x87::{NativeF32Bits, NativeX87Error, X87Chop53, X87Ordering, X87Value};

fn channel_byte(value: X87Value) -> Result<u8, NativeX87Error> {
    let zero = X87Chop53::load_i32(0);
    let upper = X87Chop53::load_i32(255);
    let value = if X87Chop53::compare(value, zero) == X87Ordering::Less {
        zero
    } else if X87Chop53::compare(value, upper) == X87Ordering::Greater {
        upper
    } else {
        value
    };
    Ok(X87Chop53::ftol_i64(value)? as u8)
}

/// `RGBClass @661190`: multiply encoded channel bytes by the supplied float,
/// clamp to0..255, then Math_ftol. A host f32 product can round up before ftol.
pub fn scale_rgb8(rgb: [u8; 3], factor: NativeF32Bits) -> Result<[u8; 3], NativeX87Error> {
    let factor = X87Chop53::load_f32(factor)?;
    let mut result = [0; 3];
    for (output, source) in result.iter_mut().zip(rgb) {
        *output = channel_byte(X87Chop53::mul(
            X87Chop53::load_i32(i32::from(source)),
            factor,
        ))?;
    }
    Ok(result)
}

/// `RGBClass @661020`: `(1-t)*source + t*target`, followed by channel clamp
/// and Math_ftol. Preserve the two weighted products rather than rearranging
/// to `source+(target-source)*t`; both operations and caller float stores matter.
pub fn interpolate_rgb8(
    source: [u8; 3],
    target: [u8; 3],
    fraction: NativeF32Bits,
) -> Result<[u8; 3], NativeX87Error> {
    let fraction = X87Chop53::load_f32(fraction)?;
    let remaining = X87Chop53::sub(X87Chop53::load_i32(1), fraction);
    let mut result = [0; 3];
    for channel in 0..3 {
        result[channel] = channel_byte(X87Chop53::add(
            X87Chop53::mul(X87Chop53::load_i32(i32::from(source[channel])), remaining),
            X87Chop53::mul(X87Chop53::load_i32(i32::from(target[channel])), fraction),
        ))?;
    }
    Ok(result)
}
