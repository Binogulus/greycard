//! The planes a fit runs on: a frame's luminance, its log, and the
//! pyramid over it.

use rayon::prelude::*;

use super::options::Options;
use crate::image::{CameraImage, WorkingImage};

/// The working space's luminance weights, as the tone and haze
/// operations use them.
pub(super) const LUMA: [f32; 3] = [0.2627, 0.6780, 0.0593];

/// The luminance of a working-space image, for [`fit`](super::fit).
pub fn luminance(image: &WorkingImage) -> Vec<f32> {
    image
        .data
        .par_chunks(WorkingImage::CHANNELS)
        .map(|px| LUMA[0] * px[0] + LUMA[1] * px[1] + LUMA[2] * px[2])
        .collect()
}

/// The luminance of a camera-space image: the mosaic's own weighting,
/// green counted twice, since camera RGB has no colorimetry yet.
pub fn camera_luminance(image: &CameraImage) -> Vec<f32> {
    image
        .data
        .par_chunks(CameraImage::CHANNELS)
        .map(|px| 0.25 * px[0] + 0.5 * px[1] + 0.25 * px[2])
        .collect()
}

/// A single-channel image.
pub(super) struct Plane {
    pub(super) data: Vec<f32>,
    pub(super) width: usize,
    pub(super) height: usize,
}

/// The log of the luminance in stops, floored `floor_stops` below the
/// frame's median, so that two exposures of one scene differ by a
/// constant everywhere, the floor included.
///
/// The median and not the mean. A mean is an outlier's to move: one
/// hot photosite at a thousand times the white level lifts it far
/// enough that the floor swallows the picture, and the fit is then
/// looking at a flat plane with a speck on it. Measured, before this:
/// one such pixel in a 512x384 frame moved the fit by 0.78 px. A
/// median does not notice it.
///
/// That is the only outlier defense in the module. The normal
/// equations weight every pixel alike, so a speck still pulls on the
/// fit through its own gradient — it just can no longer take the rest
/// of the frame with it.
///
/// A sample at or below zero is dark, and goes to the floor with the
/// rest of the dark. A sample that is not finite is not data at all,
/// and takes the median instead: the one value that says nothing,
/// contributing neither an error nor a gradient nor a speck for the
/// blur to spread down the pyramid. Putting it on the floor would make
/// it a black dot fourteen stops out, which is a feature, and a loud one.
pub(crate) fn log_plane(src: &[f32], floor_stops: f32) -> Vec<f32> {
    let mut logs: Vec<f32> = src
        .par_iter()
        .map(|v| {
            if v.is_finite() {
                // Zero and below have no log; the floor is applied
                // below, once there is a median to take it from.
                v.max(0.0).log2()
            } else {
                f32::NAN
            }
        })
        .collect();
    // No finite sample at all: one flat plane, which the contrast test
    // refuses a moment later.
    let Some(middle) = median(&logs) else {
        return vec![0.0; src.len()];
    };
    let floor = middle - floor_stops;
    logs.par_iter_mut().for_each(|l| {
        *l = if l.is_nan() { middle } else { l.max(floor) };
    });
    logs
}

/// The median of the finite values, to a quarter of a stop, by
/// histogram: one pass, and exact enough for a floor fourteen stops
/// under it.
///
/// A quarter of a stop is also a bin width that a change of exposure
/// by whole stops lands on exactly, so two frames a stop apart get
/// medians exactly a stop apart and floors that clamp the same
/// samples.
fn median(logs: &[f32]) -> Option<f32> {
    const LOW: f32 = -96.0;
    const STEP: f32 = 0.25;
    const BINS: usize = 768;
    let parts: Vec<[u32; BINS]> = logs
        .par_chunks(1 << 16)
        .map(|chunk| {
            let mut bins = [0u32; BINS];
            for v in chunk {
                // NaN for a sample that had no log, and the negative
                // infinity log2(0) gives: neither is a value.
                if !v.is_finite() {
                    continue;
                }
                // A float cast saturates, so a log far below the range
                // lands in the first bin rather than wrapping.
                let k = ((v - LOW) / STEP) as usize;
                bins[k.min(BINS - 1)] += 1;
            }
            bins
        })
        .collect();
    let mut bins = [0u64; BINS];
    for part in &parts {
        for (b, p) in bins.iter_mut().zip(part) {
            *b += *p as u64;
        }
    }
    let total: u64 = bins.iter().sum();
    if total == 0 {
        return None;
    }
    let half = total.div_ceil(2);
    let mut seen = 0u64;
    for (k, count) in bins.iter().enumerate() {
        seen += count;
        if seen >= half {
            return Some(LOW + (k as f32 + 0.5) * STEP);
        }
    }
    None
}

/// The pyramid, level 0 first. The base is taken, not copied.
pub(super) fn pyramid(
    base: Vec<f32>,
    width: usize,
    height: usize,
    options: &Options,
) -> Vec<Plane> {
    let mut levels = vec![Plane {
        data: base,
        width,
        height,
    }];
    while levels.len() < options.max_levels.max(1) {
        let top = levels.last().expect("a pyramid has a base");
        if top.width.min(top.height) / 2 < options.min_side.max(3) {
            break;
        }
        levels.push(downsample(top));
    }
    levels
}

/// Blur by the binomial `[1 4 6 4 1] / 16` and keep every other
/// sample, separably, the taps clamped at the border.
fn downsample(src: &Plane) -> Plane {
    downsample_view(&src.data, src.width, src.height)
}

/// [`downsample`] of a plane held as a slice.
pub(super) fn downsample_view(data: &[f32], w: usize, h: usize) -> Plane {
    const TAPS: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
    let ow = w.div_ceil(2);
    let oh = h.div_ceil(2);
    let mut rows = vec![0.0f32; ow * h];
    rows.par_chunks_mut(ow)
        .zip(data.par_chunks(w))
        .for_each(|(out, row)| {
            for (x, o) in out.iter_mut().enumerate() {
                let c = 2 * x;
                let mut sum = 0.0;
                for (k, tap) in TAPS.iter().enumerate() {
                    let i = (c + k).saturating_sub(2).min(w - 1);
                    sum += tap * row[i];
                }
                *o = sum;
            }
        });
    let mut out = vec![0.0f32; ow * oh];
    out.par_chunks_mut(ow).enumerate().for_each(|(y, line)| {
        let c = 2 * y;
        for (x, o) in line.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (k, tap) in TAPS.iter().enumerate() {
                let j = (c + k).saturating_sub(2).min(h - 1);
                sum += tap * rows[j * ow + x];
            }
            *o = sum;
        }
    });
    Plane {
        data: out,
        width: ow,
        height: oh,
    }
}

/// A level's mean and deviation, in stops.
pub(super) fn moments(src: &Plane) -> (f64, f64) {
    let n = src.data.len() as f64;
    let mean = src.data.iter().map(|v| *v as f64).sum::<f64>() / n;
    let var = src
        .data
        .iter()
        .map(|v| {
            let d = *v as f64 - mean;
            d * d
        })
        .sum::<f64>()
        / n;
    (mean, var.sqrt())
}

/// The level with its own mean taken off and a *shared* deviation
/// divided out.
///
/// The mean is what carries the exposure difference away, and it has
/// to be each frame's own. The deviation is the reference's for both
/// frames: dividing each by its own would put a gain between them
/// wherever their content is not quite the same — the edges a shift
/// brings in, a lens's vignetting — and a gain is a mismatch the fit
/// would try to pay for with motion. One shared divisor is only a
/// change of units.
///
/// The samples are taken from `src` and changed where they are; its size
/// stays.
pub(super) fn standardized(src: &mut Plane, mean: f64, deviation: f64) -> Plane {
    let scale = if deviation.is_finite() && deviation > 0.0 {
        1.0 / deviation
    } else {
        0.0
    };
    let mut data = std::mem::take(&mut src.data);
    data.par_iter_mut()
        .for_each(|v| *v = ((*v as f64 - mean) * scale) as f32);
    Plane {
        data,
        width: src.width,
        height: src.height,
    }
}
