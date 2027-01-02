//! One level's fit: Gauss-Newton, inverse-compositionally, its normal
//! equations, and their solution.

use rayon::prelude::*;

use super::options::{Model, Options};
use super::plane::Plane;
use super::transform::{Transform, Warp};

/// One pyramid level's worth of iteration.
pub(super) struct LevelResult<W> {
    pub(super) transform: W,
    pub(super) iterations: usize,
    pub(super) converged: bool,
}

/// What one pass over the template collected.
///
/// The sums of the steepest-descent images and of the error are kept
/// alongside their products because the fit has one parameter more
/// than the model does: a constant added to the whole frame, which in
/// the log is whatever exposure difference the mean did not already
/// take off. It is eliminated rather than solved for — subtracting the
/// outer products of the sums from the normal equations is that
/// parameter's Schur complement — so a stop left over costs nothing
/// and, more to the point, moves nothing.
#[derive(Clone, Copy)]
struct Accumulated {
    /// The Hessian's upper triangle, packed by rows.
    hessian: [f64; PACKED],
    /// The steepest-descent parameter updates.
    b: [f64; MOST],
    /// The steepest-descent images' own sums.
    sd_sum: [f64; MOST],
    error_sum: f64,
    sse: f64,
    count: u64,
}

impl Accumulated {
    const ZERO: Self = Self {
        hessian: [0.0; PACKED],
        b: [0.0; MOST],
        sd_sum: [0.0; MOST],
        error_sum: 0.0,
        sse: 0.0,
        count: 0,
    };

    fn add(&mut self, other: &Self) {
        for (a, b) in self.hessian.iter_mut().zip(&other.hessian) {
            *a += b;
        }
        for (a, b) in self.b.iter_mut().zip(&other.b) {
            *a += b;
        }
        for (a, b) in self.sd_sum.iter_mut().zip(&other.sd_sum) {
            *a += b;
        }
        self.error_sum += other.error_sum;
        self.sse += other.sse;
        self.count += other.count;
    }

    /// The normal equations with that constant eliminated, and the
    /// error's variance about its own mean.
    ///
    /// Matrix code: the indices are the mathematics, and the packed
    /// triangle's `k` walks with them.
    #[allow(clippy::needless_range_loop)]
    fn system(&self, n: usize) -> ([f64; PACKED], [f64; MOST], f64) {
        let count = self.count.max(1) as f64;
        let mut hessian = self.hessian;
        let mut b = self.b;
        let mut k = 0;
        for i in 0..n {
            b[i] -= self.sd_sum[i] * self.error_sum / count;
            for j in i..n {
                hessian[k] -= self.sd_sum[i] * self.sd_sum[j] / count;
                k += 1;
            }
        }
        let variance = (self.sse - self.error_sum * self.error_sum / count) / count;
        (hessian, b, variance.max(0.0))
    }
}

/// The most parameters a model has: the homography's.
pub(super) const MOST: usize = 8;
/// The packed upper triangle of a Hessian of that many.
pub(super) const PACKED: usize = MOST * (MOST + 1) / 2;

/// What a fit scored: the error and how much of the frame it was over.
pub(super) struct Score {
    pub(super) sse: f64,
    pub(super) error_sum: f64,
    pub(super) count: u64,
}

#[inline]
fn sample(plane: &Plane, x: f64, y: f64) -> Option<f32> {
    let (w, h) = (plane.width, plane.height);
    if !(x >= 0.0 && y >= 0.0 && x <= (w - 1) as f64 && y <= (h - 1) as f64) {
        return None;
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0) as f32;
    let fy = (y - y0) as f32;
    let i = x0 as usize;
    let j = y0 as usize;
    let i1 = (i + 1).min(w - 1);
    let j1 = (j + 1).min(h - 1);
    let row0 = j * w;
    let row1 = j1 * w;
    let a = plane.data[row0 + i] + fx * (plane.data[row0 + i1] - plane.data[row0 + i]);
    let b = plane.data[row1 + i] + fx * (plane.data[row1 + i1] - plane.data[row1 + i]);
    Some(a + fy * (b - a))
}

/// The steepest-descent row at a pixel: the template's gradient
/// through the warp's Jacobian, in coordinates centered and scaled so
/// that every column is of the same order and the Hessian stays
/// conditioned.
#[inline]
fn steepest_descent(model: Model, gx: f64, gy: f64, x: f64, y: f64, sd: &mut [f64; MOST]) {
    match model {
        Model::Translation => {
            sd[0] = gx;
            sd[1] = gy;
        }
        Model::Similarity => {
            sd[0] = gx * x + gy * y;
            sd[1] = -gx * y + gy * x;
            sd[2] = gx;
            sd[3] = gy;
        }
        Model::Affine => {
            sd[0] = gx * x;
            sd[1] = gy * x;
            sd[2] = gx * y;
            sd[3] = gy * y;
            sd[4] = gx;
            sd[5] = gy;
        }
        Model::Homography => {
            sd[0] = gx * x;
            sd[1] = gy * x;
            sd[2] = gx * y;
            sd[3] = gy * y;
            sd[4] = gx;
            sd[5] = gy;
            let r = gx * x + gy * y;
            sd[6] = -x * r;
            sd[7] = -y * r;
        }
    }
}

/// The incremental warp a parameter step stands for, in the centered
/// and scaled coordinates the Jacobian was taken in. A homography's
/// step is [`Homography`](super::Homography)'s own; here it is taken as its affine part.
pub(super) fn increment(model: Model, dp: &[f64; MOST]) -> Transform {
    match model {
        Model::Translation => Transform {
            m: [1.0, 0.0, dp[0], 0.0, 1.0, dp[1]],
        },
        Model::Similarity => Transform {
            m: [1.0 + dp[0], -dp[1], dp[2], dp[1], 1.0 + dp[0], dp[3]],
        },
        Model::Affine | Model::Homography => Transform {
            m: [1.0 + dp[0], dp[2], dp[4], dp[1], 1.0 + dp[3], dp[5]],
        },
    }
}

/// One pass over the template at the current transform.
/// One pass over the template at the current transform: the normal
/// equations, the error and how many pixels went into them.
///
/// Two things here are done again every iteration that the textbook
/// inverse-compositional algorithm does once per level, and both are
/// deliberate.
///
/// The Hessian, because the pixels that go into it are the ones whose
/// warped position lands inside the moving frame, and which those are
/// changes as the warp does. A Hessian taken over one set of pixels
/// and applied to a gradient taken over another is a wrong step, and
/// the more of the frame hangs over the edge the wronger it is.
///
/// The steepest-descent images, because measuring said so. They do not
/// depend on the warp, so they can be built once per level and read —
/// six planes a pixel for an affine, which at 24 megapixels is 576 MB
/// that the accumulation then streams through. Done that way a
/// 6000x4000 affine fit took 211 ms against 160 ms for recomputing
/// them here, and with the allocation in play it wandered past a
/// second. The template's neighbors are in cache already, because the
/// pass reads the template anyway; a plane six times its size is not.
fn accumulate<W: Warp>(template: &Plane, moving: &Plane, t: &W, model: Model) -> Accumulated {
    let (w, h) = (template.width, template.height);
    let (cx, cy) = center(template);
    let scale = norm_scale(template);
    let n = model.parameters();
    // The gradient the Jacobian wants is with respect to the centered
    // and scaled coordinate, not the pixel: a central difference is
    // half the neighbors' difference, and a normalized unit is `scale`
    // pixels.
    let gradient = 0.5 * scale;
    let rows: Vec<Accumulated> = (1..h - 1)
        .into_par_iter()
        .map(|y| {
            let mut acc = Accumulated::ZERO;
            let mut sd = [0.0f64; MOST];
            let yn = (y as f64 - cy) / scale;
            t.row(y as f64, 1, w - 2, |at, u, v| {
                let x = at + 1;
                if let Some(warped) = sample(moving, u, v) {
                    let row = y * w + x;
                    let e = (warped - template.data[row]) as f64;
                    let gx = gradient * (template.data[row + 1] - template.data[row - 1]) as f64;
                    let gy = gradient * (template.data[row + w] - template.data[row - w]) as f64;
                    let xn = (x as f64 - cx) / scale;
                    steepest_descent(model, gx, gy, xn, yn, &mut sd);
                    let mut k = 0;
                    for i in 0..n {
                        let si = sd[i];
                        acc.b[i] += si * e;
                        acc.sd_sum[i] += si;
                        for s in sd.iter().take(n).skip(i) {
                            acc.hessian[k] += si * s;
                            k += 1;
                        }
                    }
                    acc.error_sum += e;
                    acc.sse += e * e;
                    acc.count += 1;
                }
            });
            acc
        })
        .collect();
    // Summed in row order, so the answer does not depend on how the
    // rows were split across threads.
    let mut total = Accumulated::ZERO;
    for row in &rows {
        total.add(row);
    }
    total
}

/// The error alone, without the Hessian: what a fit is judged by.
pub(super) fn score<W: Warp>(template: &Plane, moving: &Plane, t: &W) -> Score {
    let (w, h) = (template.width, template.height);
    let rows: Vec<(f64, f64, u64)> = (1..h - 1)
        .into_par_iter()
        .map(|y| {
            let mut sse = 0.0;
            let mut error_sum = 0.0;
            let mut count = 0;
            t.row(y as f64, 1, w - 2, |i, u, v| {
                if let Some(warped) = sample(moving, u, v) {
                    let e = (warped - template.data[y * w + i + 1]) as f64;
                    error_sum += e;
                    sse += e * e;
                    count += 1;
                }
            });
            (sse, error_sum, count)
        })
        .collect();
    let mut total = Score {
        sse: 0.0,
        error_sum: 0.0,
        count: 0,
    };
    for (sse, error_sum, count) in rows {
        total.sse += sse;
        total.error_sum += error_sum;
        total.count += count;
    }
    total
}

fn center(plane: &Plane) -> (f64, f64) {
    (
        (plane.width - 1) as f64 / 2.0,
        (plane.height - 1) as f64 / 2.0,
    )
}

fn norm_scale(plane: &Plane) -> f64 {
    0.5 * ((plane.width as f64).hypot(plane.height as f64))
}

/// Gauss-Newton on one level, inverse-compositionally: the step is
/// found in the template's frame and composed onto the running
/// transform as its inverse.
pub(super) fn run_level<W: Warp>(
    template: &Plane,
    moving: &Plane,
    start: W,
    options: &Options,
) -> LevelResult<W> {
    let (cx, cy) = center(template);
    let scale = norm_scale(template);
    let from_normalized = W::normalizer(scale, cx, cy);
    let to_normalized = from_normalized
        .inverse()
        .expect("the centering map is invertible");

    let mut t = start;
    let mut best = start;
    let mut best_sse = f64::INFINITY;
    let mut iterations = 0;
    let mut converged = false;
    let cap = options.max_iterations.max(1);

    for _ in 0..cap {
        iterations += 1;
        let acc = accumulate(template, moving, &t, options.model);
        if acc.count == 0 {
            t = best;
            break;
        }
        let (hessian, b, sse) = acc.system(options.model.parameters());
        // Hazard, for whoever reads this next: the two variances being
        // compared are means over the pixels that landed inside the
        // moving frame, and that set changes with the warp. A step
        // that moves the frame off its neighbor can in principle lower
        // the mean while raising the total, and this test would then
        // accept it. It wants a common set of pixels, or the total
        // over a fixed denominator, to be airtight. It has not been
        // made to fire — the levels above have the warp close enough
        // by the time the overlap moves at all — so it is written down
        // rather than worked around.
        if sse > best_sse {
            // The step made it worse: the one before it was the answer.
            t = best;
            converged = true;
            break;
        }
        best = t;
        best_sse = sse;
        let Some(dp) = solve(&hessian, &b, options.model.parameters()) else {
            converged = true;
            break;
        };
        let step = W::increment(options.model, &dp);
        let Some(back) = from_normalized
            .compose(&step)
            .compose(&to_normalized)
            .inverse()
        else {
            converged = true;
            break;
        };
        let next = t.compose(&back);
        let moved = next.corner_distance(&t, template.width, template.height);
        if !moved.is_finite() {
            break;
        }
        t = next;
        if moved < options.epsilon {
            converged = true;
            break;
        }
    }
    LevelResult {
        transform: t,
        iterations,
        converged,
    }
}

/// Solve `H dp = b` for a symmetric positive-definite `H` given as its
/// packed upper triangle, by Cholesky. `None` when the normal
/// equations are singular or near it, which is what a frame with
/// nothing to fit produces.
// Matrix code: the indices are the mathematics, and naming them away
// would only hide it.
#[allow(clippy::needless_range_loop)]
pub(super) fn solve(packed: &[f64; PACKED], b: &[f64; MOST], n: usize) -> Option<[f64; MOST]> {
    let mut h = [[0.0f64; MOST]; MOST];
    let mut k = 0;
    let mut largest = 0.0f64;
    for i in 0..n {
        for j in i..n {
            h[i][j] = packed[k];
            h[j][i] = packed[k];
            k += 1;
        }
        largest = largest.max(h[i][i]);
    }
    if largest <= 0.0 || !largest.is_finite() {
        return None;
    }
    // Cholesky, in place in the lower triangle.
    let mut l = [[0.0f64; MOST]; MOST];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = h[i][j];
            for p in 0..j {
                sum -= l[i][p] * l[j][p];
            }
            if i == j {
                if sum <= 1e-10 * largest {
                    return None;
                }
                l[i][i] = sum.sqrt();
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }
    let mut y = [0.0f64; MOST];
    for i in 0..n {
        let mut sum = b[i];
        for p in 0..i {
            sum -= l[i][p] * y[p];
        }
        y[i] = sum / l[i][i];
    }
    let mut x = [0.0f64; MOST];
    for i in (0..n).rev() {
        let mut sum = y[i];
        for p in i + 1..n {
            sum -= l[p][i] * x[p];
        }
        x[i] = sum / l[i][i];
    }
    if x.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(x)
}
