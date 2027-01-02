//! A finished pixel's samples in the file: a grey space's one channel,
//! and eight bits dithered.

use super::output::Output;
use crate::watermark::Channel;

/// The grey of a pixel under the sRGB curve: its luma, Y′, Rec. 709's
/// weights (sRGB's luminance weights) on the encoded channels rather
/// than on the linear light. On a neutral pixel the two are the one
/// value; on a toned one luma is the picture desaturated as the sRGB
/// export holds it, and the grey file's light through its profile is
/// that sRGB file's.
pub(crate) fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A grey space's sample of a pixel the finish encoded under the sRGB
/// curve: its [`luma`] on `space`'s curve, rounded once.
pub(super) fn grey_sample<T: Channel>(px: [f32; 3], space: &Output) -> T {
    T::from_f32(space.recode(0, luma(px)) * T::MAX)
}

/// An 8-bit sample of `v`, a value 0 to 1 already on the file's curve,
/// at column `x` and row `y` of the output and in `channel`: rounded
/// after a dither of triangular density one level either side, so a
/// slow ramp comes out as a fine grain between two levels rather than
/// as bands a level apart, its mean the ramp's own.
///
/// Triangular rather than rectangular: its noise is the same at every
/// value, where a rectangular one's vanishes at the levels and so
/// leaves a stripe of clean pixels at each, a band of its own; and
/// white rather than blue, since a JPEG keeps a blue noise's high
/// frequencies least and gave the bands back where white noise kept
/// fewer of them. The price is that a value exactly on a level is
/// dithered too, a level off in a quarter of its pixels.
///
/// Within a level of black or white the dither narrows, to nothing
/// within half a level: a blown sky the rail holds a hair under white
/// (§735) stays solid 255, and a shadow a hair over black solid 0,
/// where a full dither clamped at the end would speckle them and pull
/// their mean in. The width `2d - 1` of the distance `d` to the end
/// is continuous and never reaches past the end, so nothing is
/// clamped; that last level is rounded more than dithered.
///
/// Drawn from the pixel's place alone, so an export made twice is the
/// same bytes; never more than a level from the rounded value.
pub fn dithered(v: f32, x: usize, y: usize, channel: usize) -> u8 {
    let level = (v * 255.0).clamp(0.0, 255.0);
    let width = (2.0 * level.min(255.0 - level) - 1.0).clamp(0.0, 1.0);
    if width == 0.0 {
        return level.round() as u8;
    }
    let h = mix(mix(x as u32 ^ mix(y as u32)) ^ (channel as u32 + 1).wrapping_mul(0x9e37_79b9));
    // Two uniforms on (0, 1), sixteen bits each: their difference is
    // the triangle on (-1, 1).
    let a = ((h & 0xffff) as f32 + 0.5) / 65536.0;
    let b = ((h >> 16) as f32 + 0.5) / 65536.0;
    (level + width * (a - b)).round() as u8
}

/// The lowest JPEG quality an export is dithered at. Below it the
/// encoder's quantization strips the dither's grain from smooth areas
/// and leaves its remnant as 8x8 block staircases at the band edges,
/// worse than the plain bands; at and above it enough of the grain
/// survives to smooth them. Measured on slow clean ramps through the
/// export's JPEG encoder, the band left after a 32-pixel blur in
/// levels, rounded against dithered: grey 0.26 against 0.32 at 80,
/// 0.22 at 90, 0.13 at 95, 0.10 at 100; a dark sRGB blue 0.67 against
/// 0.76 at 90 and 0.74 at 92, 0.59 at 95, 0.48 at 100; a red 0.60
/// against 0.65 at 80, 0.47 at 95. Every case measured is better at 95
/// and above, and some are worse at 92 and under. PNG and WebP,
/// lossless, are always dithered (0.26 against 0.01).
pub const DITHER_JPEG_QUALITY: u8 = 95;

/// A 32-bit integer hash (Wellons's `lowbias32`): every bit of the
/// input reaches every bit of the output.
fn mix(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}
