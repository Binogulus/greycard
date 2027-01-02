//! A frame resampled through a transform.

use rayon::prelude::*;

use super::transform::Transform;
use crate::image::{CameraImage, WorkingImage};

/// What a sample outside the source becomes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edge {
    /// This value.
    Fill(f32),
    /// The nearest sample the source has.
    Clamp,
}

/// How a warp resamples a frame: every warp here and the panorama's
/// canvas take one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kernel {
    Bilinear,
    /// Catmull-Rom, four taps an axis.
    Cubic,
    /// Lanczos with three lobes, six taps an axis: what a merge
    /// resamples a frame it keeps with, since bilinear softens more
    /// than a merge's weighting gains back. It rings at a hard edge,
    /// a few percent of the step; a merge clamps the warp to the
    /// frame's range ([`sample_range`]).
    Lanczos3,
}

impl Kernel {
    /// Its name in a merge's tag.
    pub fn name(self) -> &'static str {
        match self {
            Kernel::Bilinear => "bilinear",
            Kernel::Cubic => "cubic",
            Kernel::Lanczos3 => "lanczos3",
        }
    }

    /// The kernel of that name.
    pub fn named(name: &str) -> Option<Kernel> {
        [Kernel::Bilinear, Kernel::Cubic, Kernel::Lanczos3]
            .into_iter()
            .find(|k| k.name() == name)
    }

    /// Taps a side.
    pub fn reach(self) -> isize {
        match self {
            Kernel::Bilinear => 1,
            Kernel::Cubic => 2,
            Kernel::Lanczos3 => 3,
        }
    }

    /// The weights of the taps about a position `t` (0 to 1) past the
    /// sample before it: the taps from `1 - reach` to `reach` samples
    /// on. Lanczos's from three sines a position rather than two a tap:
    /// `sin(pi (t - o)) = (-1)^o sin(pi t)`, and the third-period sine
    /// of `t - o` by the angle-difference rule.
    #[inline]
    pub(crate) fn taps(self, t: f64) -> [f64; 6] {
        let mut w = [0.0f64; 6];
        let reach = self.reach();
        if self == Kernel::Lanczos3 {
            use std::f64::consts::PI;
            // cos and sin of pi o / 3, o from -2 to 3.
            const COS: [f64; 6] = [-0.5, 0.5, 1.0, 0.5, -0.5, -1.0];
            const SIN: [f64; 6] = [
                -0.866_025_403_784_438_6,
                -0.866_025_403_784_438_6,
                0.0,
                0.866_025_403_784_438_6,
                0.866_025_403_784_438_6,
                0.0,
            ];
            let s1 = (PI * t).sin();
            let (s3, c3) = (PI * t / 3.0).sin_cos();
            for (i, w) in w.iter_mut().enumerate() {
                let o = i as f64 - 2.0;
                let a = t - o;
                if a.abs() < 1e-9 {
                    *w = 1.0;
                    continue;
                }
                let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                let third = s3 * COS[i] - c3 * SIN[i];
                *w = 3.0 * sign * s1 * third / (PI * PI * a * a);
            }
            return w;
        }
        for (i, w) in w.iter_mut().enumerate().take((2 * reach) as usize) {
            *w = self.weight(t - (i as isize - reach + 1) as f64);
        }
        w
    }

    #[inline]
    pub(crate) fn weight(self, t: f64) -> f64 {
        let a = t.abs();
        match self {
            Kernel::Bilinear => (1.0 - a).max(0.0),
            Kernel::Cubic => {
                if a < 1.0 {
                    1.5 * a * a * a - 2.5 * a * a + 1.0
                } else if a < 2.0 {
                    -0.5 * a * a * a + 2.5 * a * a - 4.0 * a + 2.0
                } else {
                    0.0
                }
            }
            Kernel::Lanczos3 => {
                if a < 1e-9 {
                    1.0
                } else if a < 3.0 {
                    let p = std::f64::consts::PI * a;
                    3.0 * p.sin() * (p / 3.0).sin() / (p * p)
                } else {
                    0.0
                }
            }
        }
    }

    /// The taps about `t` as `f32`, normalized to sum to one, so a
    /// flat picture stays flat whatever the position.
    #[inline]
    fn normalized(self, t: f64) -> [f32; 6] {
        let w = self.taps(t);
        let n = (2 * self.reach()) as usize;
        let sum: f64 = w[..n].iter().sum();
        let mut out = [0.0f32; 6];
        for (o, w) in out.iter_mut().zip(&w[..n]) {
            *o = (w / sum) as f32;
        }
        out
    }
}

/// The least and the most finite sample of `src`: what a merge clamps
/// a frame it warped with a ringing kernel to ([`clamp_samples`]), so
/// a ring at a hard edge puts no sample below the frame's darkest or
/// over its brightest. `(0, 0)` for a source with none.
pub fn sample_range(src: &[f32]) -> (f32, f32) {
    let (lo, hi) = src
        .par_iter()
        .filter(|v| v.is_finite())
        .fold(
            || (f32::INFINITY, f32::NEG_INFINITY),
            |(lo, hi), &v| (lo.min(v), hi.max(v)),
        )
        .reduce(
            || (f32::INFINITY, f32::NEG_INFINITY),
            |a, b| (a.0.min(b.0), a.1.max(b.1)),
        );
    if lo <= hi { (lo, hi) } else { (0.0, 0.0) }
}

/// Every sample of `samples` held to `range`; one not a number (an
/// [`Edge::Fill`] of it) stays as it is.
pub fn clamp_samples(samples: &mut [f32], range: (f32, f32)) {
    let (lo, hi) = range;
    samples.par_iter_mut().for_each(|v| *v = v.clamp(lo, hi));
}

/// `src` resampled through `t` by `kernel`: the output's `(x, y)` is
/// `src` at `t.apply(x, y)`.
///
/// With the transform a [`fit`](super::fit) returned, this is the moving frame put
/// into the reference's frame, ready to merge.
///
/// An output with no width or no height is empty; a source with no
/// width or no height puts [`Edge`] everywhere, since every sample of
/// it is outside.
#[allow(clippy::too_many_arguments)]
pub fn warp_plane(
    src: &[f32],
    width: usize,
    height: usize,
    out_width: usize,
    out_height: usize,
    t: &Transform,
    edge: Edge,
    kernel: Kernel,
) -> Vec<f32> {
    assert_eq!(src.len(), width * height);
    warp_interleaved(
        src,
        (width, height, 1),
        (out_width, out_height),
        t,
        edge,
        kernel,
    )
}

/// [`warp_plane`] for interleaved samples of any channel count, at
/// the source's own size: what a merge warps a frame with when it
/// does not care which space the samples are in.
pub fn warp_samples(
    src: &[f32],
    width: usize,
    height: usize,
    channels: usize,
    t: &Transform,
    edge: Edge,
    kernel: Kernel,
) -> Vec<f32> {
    assert_eq!(src.len(), width * height * channels);
    warp_interleaved(
        src,
        (width, height, channels),
        (width, height),
        t,
        edge,
        kernel,
    )
}

/// [`warp_plane`] for a working-space image, at its own size.
pub fn warp_image(src: &WorkingImage, t: &Transform, edge: Edge, kernel: Kernel) -> WorkingImage {
    let data = warp_interleaved(
        &src.data,
        (src.width, src.height, WorkingImage::CHANNELS),
        (src.width, src.height),
        t,
        edge,
        kernel,
    );
    WorkingImage {
        width: src.width,
        height: src.height,
        data,
    }
}

/// [`warp_plane`] for a camera-space image, at its own size: where a
/// stack is merged.
pub fn warp_camera_image(
    src: &CameraImage,
    t: &Transform,
    edge: Edge,
    kernel: Kernel,
) -> CameraImage {
    let data = warp_interleaved(
        &src.data,
        (src.width, src.height, CameraImage::CHANNELS),
        (src.width, src.height),
        t,
        edge,
        kernel,
    );
    CameraImage {
        width: src.width,
        height: src.height,
        data,
    }
}

/// `size` is the source's width, height, and channels; `out` the
/// warped picture's width and height.
fn warp_interleaved(
    src: &[f32],
    size: (usize, usize, usize),
    out: (usize, usize),
    t: &Transform,
    edge: Edge,
    kernel: Kernel,
) -> Vec<f32> {
    let (width, height, channels) = size;
    let (out_width, out_height) = out;
    assert_eq!(src.len(), width * height * channels);
    if out_width == 0 || out_height == 0 {
        return Vec::new();
    }
    if width == 0 || height == 0 {
        // Every sample is outside a frame with no pixels in it.
        let outside = match edge {
            Edge::Fill(value) => value,
            Edge::Clamp => 0.0,
        };
        return vec![outside; out_width * out_height * channels];
    }
    let mut out = vec![0.0f32; out_width * out_height * channels];
    out.par_chunks_mut(out_width * channels)
        .enumerate()
        .for_each(|(y, line)| warp_row(line, y, src, size, t, edge, kernel));
    out
}

/// Row `y` of a warp into `line`. Out of the closure, so `line` and
/// what it reads are arguments: the closure's row comes from memory,
/// and every write through it would make the compiler read the
/// captured source, sizes, and transform again (§165).
#[inline(never)]
fn warp_row(
    line: &mut [f32],
    y: usize,
    src: &[f32],
    size: (usize, usize, usize),
    t: &Transform,
    edge: Edge,
    kernel: Kernel,
) {
    let (width, height, channels) = size;
    let wide = kernel != Kernel::Bilinear;
    let (mut u, mut v) = t.apply(0.0, y as f64);
    for px in line.chunks_mut(channels) {
        let inside = u >= 0.0 && v >= 0.0 && u <= (width - 1) as f64 && v <= (height - 1) as f64;
        match (inside, edge) {
            (false, Edge::Fill(value)) => px.fill(value),
            _ if wide => {
                let cu = u.clamp(0.0, (width - 1) as f64);
                let cv = v.clamp(0.0, (height - 1) as f64);
                wide_sample(src, size, (cu, cv), kernel, px);
            }
            _ => {
                let cu = u.clamp(0.0, (width - 1) as f64);
                let cv = v.clamp(0.0, (height - 1) as f64);
                let x0 = cu.floor();
                let y0 = cv.floor();
                let fx = (cu - x0) as f32;
                let fy = (cv - y0) as f32;
                let i = x0 as usize;
                let j = y0 as usize;
                let i1 = (i + 1).min(width - 1);
                let j1 = (j + 1).min(height - 1);
                let (r0, r1) = (j * width, j1 * width);
                for (c, o) in px.iter_mut().enumerate() {
                    let p00 = src[(r0 + i) * channels + c];
                    let p01 = src[(r0 + i1) * channels + c];
                    let p10 = src[(r1 + i) * channels + c];
                    let p11 = src[(r1 + i1) * channels + c];
                    let a = p00 + fx * (p01 - p00);
                    let b = p10 + fx * (p11 - p10);
                    *o = a + fy * (b - a);
                }
            }
        }
        u += t.m[0];
        v += t.m[3];
    }
}

/// One pixel of `src` (`size` its width, height, and channels) at
/// `at`, inside it, by a kernel wider than bilinear: the 2-D sum of
/// the separable kernel's taps, the taps past the edge held to it.
/// Direct for any transform; a translation's taps are the same at
/// every pixel, and computing them each time costs a few trig calls a
/// pixel, which measured under a second on a 45 MP frame.
// Grid code: the indices are the mathematics.
#[allow(clippy::needless_range_loop)]
#[inline]
fn wide_sample(
    src: &[f32],
    size: (usize, usize, usize),
    at: (f64, f64),
    kernel: Kernel,
    px: &mut [f32],
) {
    let (width, height, channels) = size;
    let (u, v) = at;
    let (x0, y0) = (u.floor(), v.floor());
    let (wx, wy) = (kernel.normalized(u - x0), kernel.normalized(v - y0));
    let reach = kernel.reach();
    let n = (2 * reach) as usize;
    let (ix, iy) = (x0 as isize - reach + 1, y0 as isize - reach + 1);
    let (w, h) = (width as isize, height as isize);
    let mut cols = [0usize; 6];
    let mut rows = [0usize; 6];
    for k in 0..n {
        cols[k] = (ix + k as isize).clamp(0, w - 1) as usize * channels;
        rows[k] = (iy + k as isize).clamp(0, h - 1) as usize * width * channels;
    }
    for (c, o) in px.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        for j in 0..n {
            let row = &src[rows[j] + c..];
            let mut acc = 0.0f32;
            for i in 0..n {
                acc += wx[i] * row[cols[i]];
            }
            sum += wy[j] * acc;
        }
        *o = sum;
    }
}
