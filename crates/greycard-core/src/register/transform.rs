//! The transforms a fit finds, an affine and a homography, and what
//! the fit needs of either.

use super::level::increment;
use super::options::Model;

/// A 2-D affine transform, row-major: `[a, b, tx, c, d, ty]` takes
/// `(x, y)` to `(a x + b y + tx, c x + d y + ty)`.
///
/// Coordinates are pixel centers: the sample at column `i`, row `j` sits
/// at `(i, j)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub m: [f64; 6],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    };

    pub fn translation(tx: f64, ty: f64) -> Self {
        Self {
            m: [1.0, 0.0, tx, 0.0, 1.0, ty],
        }
    }

    /// A uniform `scale` and a rotation of `angle` radians about
    /// `about`, then a shift of `translate`.
    pub fn similarity(scale: f64, angle: f64, about: [f64; 2], translate: [f64; 2]) -> Self {
        let (s, c) = angle.sin_cos();
        let (a, b) = (scale * c, -scale * s);
        let (cx, cy) = (about[0], about[1]);
        Self {
            m: [
                a,
                b,
                cx + translate[0] - a * cx - b * cy,
                -b,
                a,
                cy + translate[1] + b * cx - a * cy,
            ],
        }
    }

    #[inline]
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5])
    }

    /// `self` after `inner`: the transform that applies `inner` first.
    pub fn compose(&self, inner: &Transform) -> Transform {
        let (a, b) = (&self.m, &inner.m);
        Transform {
            m: [
                a[0] * b[0] + a[1] * b[3],
                a[0] * b[1] + a[1] * b[4],
                a[0] * b[2] + a[1] * b[5] + a[2],
                a[3] * b[0] + a[4] * b[3],
                a[3] * b[1] + a[4] * b[4],
                a[3] * b[2] + a[4] * b[5] + a[5],
            ],
        }
    }

    pub fn determinant(&self) -> f64 {
        self.m[0] * self.m[4] - self.m[1] * self.m[3]
    }

    /// `None` when the linear part is singular.
    pub fn inverse(&self) -> Option<Transform> {
        let det = self.determinant();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let m = &self.m;
        let (a, b, c, d) = (m[4] / det, -m[1] / det, -m[3] / det, m[0] / det);
        Some(Transform {
            m: [a, b, -(a * m[2] + b * m[5]), c, d, -(c * m[2] + d * m[5])],
        })
    }

    /// The same geometric transform written in coordinates scaled by
    /// `factor`: half resolution is 0.5.
    pub fn at_scale(&self, factor: f64) -> Transform {
        let mut t = *self;
        t.m[2] *= factor;
        t.m[5] *= factor;
        t
    }

    /// The scale the transform applies: exact for a similarity, the
    /// square root of the area factor otherwise.
    pub fn scale(&self) -> f64 {
        self.determinant().abs().sqrt()
    }

    /// The rotation in radians: exact for a similarity, the angle the
    /// x axis turns through otherwise.
    pub fn rotation(&self) -> f64 {
        self.m[3].atan2(self.m[0])
    }

    /// How far the transform moves the point `(x, y)`.
    pub fn displacement(&self, x: f64, y: f64) -> (f64, f64) {
        let (u, v) = self.apply(x, y);
        (u - x, v - y)
    }

    /// The largest distance this transform and `other` put between the
    /// same point, over the corners of a `width`×`height` frame. A
    /// frame with no width or no height is one point, the origin.
    pub fn corner_distance(&self, other: &Transform, width: usize, height: usize) -> f64 {
        let (w, h) = ((width.max(1) - 1) as f64, (height.max(1) - 1) as f64);
        [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
            .iter()
            .map(|p| {
                let (ax, ay) = self.apply(p[0], p[1]);
                let (bx, by) = other.apply(p[0], p[1]);
                (ax - bx).hypot(ay - by)
            })
            .fold(0.0, f64::max)
    }
}

/// A 2-D projective transform, row-major: `[a, b, c, d, e, f, g, h, i]`
/// takes `(x, y)` to `((a x + b y + c) / w, (d x + e y + f) / w)` with
/// `w = g x + h y + i`. Coordinates as [`Transform`]'s.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Homography {
    pub m: [f64; 9],
}

impl Default for Homography {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl From<Transform> for Homography {
    fn from(t: Transform) -> Self {
        let m = t.m;
        Self {
            m: [m[0], m[1], m[2], m[3], m[4], m[5], 0.0, 0.0, 1.0],
        }
    }
}

impl Homography {
    pub const IDENTITY: Self = Self {
        m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    };

    #[inline]
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        let w = m[6] * x + m[7] * y + m[8];
        (
            (m[0] * x + m[1] * y + m[2]) / w,
            (m[3] * x + m[4] * y + m[5]) / w,
        )
    }

    /// The denominator at `(x, y)`: positive where the point is in front
    /// of the plane the transform sees it through.
    #[inline]
    pub fn depth(&self, x: f64, y: f64) -> f64 {
        self.m[6] * x + self.m[7] * y + self.m[8]
    }

    /// `self` after `inner`: the transform that applies `inner` first.
    pub fn compose(&self, inner: &Homography) -> Homography {
        let (a, b) = (&self.m, &inner.m);
        let mut m = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                m[r * 3 + c] = (0..3).map(|k| a[r * 3 + k] * b[k * 3 + c]).sum();
            }
        }
        Homography { m }.normalized()
    }

    /// The same transform scaled so its last entry is one, when it is
    /// not near zero.
    pub fn normalized(self) -> Homography {
        let s = self.m[8];
        if s.abs() > 1e-12 && s.is_finite() {
            Homography {
                m: self.m.map(|v| v / s),
            }
        } else {
            self
        }
    }

    pub fn determinant(&self) -> f64 {
        let [a, b, c, d, e, f, g, h, i] = self.m;
        a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    }

    /// `None` when singular.
    pub fn inverse(&self) -> Option<Homography> {
        let det = self.determinant();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let [a, b, c, d, e, f, g, h, i] = self.m;
        let r = [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ];
        Some(
            Homography {
                m: r.map(|v| v / det),
            }
            .normalized(),
        )
    }

    /// The same geometric transform in coordinates scaled by `factor`.
    pub fn at_scale(&self, factor: f64) -> Homography {
        let mut m = self.m;
        m[2] *= factor;
        m[5] *= factor;
        m[6] /= factor;
        m[7] /= factor;
        Homography { m }
    }

    /// The same transform in coordinates shifted by `by`: what a
    /// transform between pixel indices is between pixel centers at
    /// halves, for `by` one half.
    pub fn shifted(&self, by: f64) -> Homography {
        let to = Homography {
            m: [1.0, 0.0, by, 0.0, 1.0, by, 0.0, 0.0, 1.0],
        };
        let from = Homography {
            m: [1.0, 0.0, -by, 0.0, 1.0, -by, 0.0, 0.0, 1.0],
        };
        to.compose(self).compose(&from)
    }

    /// The largest distance this transform and `other` put between the
    /// same point, over the corners of a `width`×`height` frame.
    pub fn corner_distance(&self, other: &Homography, width: usize, height: usize) -> f64 {
        let (w, h) = ((width.max(1) - 1) as f64, (height.max(1) - 1) as f64);
        [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
            .iter()
            .map(|p| {
                let (ax, ay) = self.apply(p[0], p[1]);
                let (bx, by) = other.apply(p[0], p[1]);
                (ax - bx).hypot(ay - by)
            })
            .fold(0.0, f64::max)
    }
}

/// What the fit needs of a transform, an affine's or a homography's.
pub(super) trait Warp: Copy + Send + Sync {
    fn compose(&self, inner: &Self) -> Self;
    fn inverse(&self) -> Option<Self>;
    fn at_scale(&self, factor: f64) -> Self;
    fn corner_distance(&self, other: &Self, width: usize, height: usize) -> f64;
    /// The scaling and shift into a level's normalized coordinates.
    fn normalizer(scale: f64, cx: f64, cy: f64) -> Self;
    /// The incremental warp a parameter step stands for.
    fn increment(model: Model, dp: &[f64; 8]) -> Self;
    /// `f(i, x, y)` for the `n` pixels of row `y` from column `x0`, at
    /// each one's warped place.
    fn row(&self, y: f64, x0: usize, n: usize, f: impl FnMut(usize, f64, f64));
}

impl Warp for Transform {
    fn compose(&self, inner: &Self) -> Self {
        Transform::compose(self, inner)
    }
    fn inverse(&self) -> Option<Self> {
        Transform::inverse(self)
    }
    fn at_scale(&self, factor: f64) -> Self {
        Transform::at_scale(self, factor)
    }
    fn corner_distance(&self, other: &Self, width: usize, height: usize) -> f64 {
        Transform::corner_distance(self, other, width, height)
    }
    fn normalizer(scale: f64, cx: f64, cy: f64) -> Self {
        Transform {
            m: [scale, 0.0, cx, 0.0, scale, cy],
        }
    }
    fn increment(model: Model, dp: &[f64; 8]) -> Self {
        increment(model, dp)
    }
    #[inline]
    fn row(&self, y: f64, x0: usize, n: usize, mut f: impl FnMut(usize, f64, f64)) {
        // Stepped along the row rather than applied at each pixel.
        let (mut u, mut v) = self.apply(x0 as f64, y);
        for i in 0..n {
            f(i, u, v);
            u += self.m[0];
            v += self.m[3];
        }
    }
}

impl Warp for Homography {
    fn compose(&self, inner: &Self) -> Self {
        Homography::compose(self, inner)
    }
    fn inverse(&self) -> Option<Self> {
        Homography::inverse(self)
    }
    fn at_scale(&self, factor: f64) -> Self {
        Homography::at_scale(self, factor)
    }
    fn corner_distance(&self, other: &Self, width: usize, height: usize) -> f64 {
        Homography::corner_distance(self, other, width, height)
    }
    fn normalizer(scale: f64, cx: f64, cy: f64) -> Self {
        Homography {
            m: [scale, 0.0, cx, 0.0, scale, cy, 0.0, 0.0, 1.0],
        }
    }
    fn increment(model: Model, dp: &[f64; 8]) -> Self {
        match model {
            Model::Homography => Homography {
                m: [
                    1.0 + dp[0],
                    dp[2],
                    dp[4],
                    dp[1],
                    1.0 + dp[3],
                    dp[5],
                    dp[6],
                    dp[7],
                    1.0,
                ],
            },
            other => increment(other, dp).into(),
        }
    }
    #[inline]
    fn row(&self, y: f64, x0: usize, n: usize, mut f: impl FnMut(usize, f64, f64)) {
        for i in 0..n {
            let (u, v) = self.apply((x0 + i) as f64, y);
            f(i, u, v);
        }
    }
}
