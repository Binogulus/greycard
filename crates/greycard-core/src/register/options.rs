//! What a fit is asked for and what it came to.

use super::transform::Transform;

/// Which transform is fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// A shift: two parameters. A tripod that was nudged.
    Translation,
    /// Shift, rotation and one scale: four parameters. Handheld
    /// frames, and focus breathing.
    Similarity,
    /// Six parameters: shift, rotation, two scales and a shear. What a
    /// distant scene's small viewpoint change looks like.
    Affine,
    /// Eight: the affine's six and the two of a perspective, a plane
    /// seen from another direction. What a camera turned about its lens
    /// does to a frame, and the keystone an affine cannot take out.
    /// Fitted by [`fit_homography_from`](super::fit_homography_from) onto a
    /// [`Homography`](super::Homography).
    Homography,
}

impl Model {
    pub fn parameters(&self) -> usize {
        match self {
            Model::Translation => 2,
            Model::Similarity => 4,
            Model::Affine => 6,
            Model::Homography => 8,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Model::Translation => "translation",
            Model::Similarity => "similarity",
            Model::Affine => "affine",
            Model::Homography => "homography",
        }
    }
}

impl std::fmt::Display for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Model {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s {
            "translation" => Ok(Model::Translation),
            "similarity" => Ok(Model::Similarity),
            "affine" => Ok(Model::Affine),
            "homography" => Ok(Model::Homography),
            other => Err(format!(
                "want translation, similarity, affine, or homography, not {other}"
            )),
        }
    }
}

/// How the fit is run.
#[derive(Debug, Clone, Copy, PartialEq)]
///
/// Every field that could be out of range is clamped rather than
/// refused: `max_levels` and `max_iterations` to at least one,
/// `min_side` to at least three, and `finest_level` to the coarsest
/// level the pyramid actually has. [`Fit::levels`] and [`Fit::finest`]
/// report what the fit ran with.
pub struct Options {
    pub model: Model,
    /// Most pyramid levels, full resolution counted as one. The
    /// default is high enough that [`Options::min_side`] is what ends
    /// the pyramid at any sensor size in use.
    pub max_levels: usize,
    /// The coarsest level keeps at least this many pixels on its short
    /// side. Smaller than about this and a level has no motion left to
    /// tell, and its border eats the rest.
    pub min_side: usize,
    /// The finest level the fit descends to: 0 is full resolution, 1
    /// half, 2 a quarter. Stopping early costs accuracy and saves most
    /// of the time, since the finest level is three quarters of the work.
    pub finest_level: usize,
    /// Iterations a level may take before it gives up.
    pub max_iterations: usize,
    /// A level has converged when an iteration moves the frame's
    /// corners by less than this many of that level's pixels.
    pub epsilon: f64,
    /// Fraction of the reference that must land inside the moving
    /// frame for the fit to be believed.
    pub min_overlap: f32,
    /// Deviation of the log luminance, in stops, below which a level
    /// is taken to have no structure to fit.
    pub min_contrast: f32,
    /// How far below the frame's median luminance the log's floor
    /// sits, in stops. Fourteen is a sensor's dynamic range and then
    /// some: what is under it is noise, and lifting it to the floor
    /// keeps the log of a black pixel finite without touching anything
    /// the fit can use.
    pub floor_stops: f32,
    /// What the gradient fit's answer is refined by, if anything. When
    /// a refinement is used, the fit's residual and overlap are scored
    /// again at the refined transform.
    pub refine: Refine,
}

/// What a fit's answer is refined by once the gradient fit has found
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Refine {
    /// Nothing: the gradient fit's answer is the answer.
    #[default]
    None,
    /// The shifts of small patches read off their phase, which a
    /// difference in blur between the frames does not move
    /// ([`refine_by_phase`](super::refine_by_phase)): for frames that differ in focus.
    Phase,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            model: Model::Similarity,
            max_levels: 12,
            min_side: 32,
            finest_level: 0,
            max_iterations: 30,
            epsilon: 0.01,
            min_overlap: 0.25,
            min_contrast: 1e-3,
            floor_stops: 14.0,
            refine: Refine::None,
        }
    }
}

/// What a fit came to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit<T = Transform> {
    /// Reference coordinates to moving coordinates: the moving frame
    /// sampled at `transform.apply(x, y)` is the reference's `(x, y)`.
    pub transform: T,
    /// Root-mean-square difference over the overlap, in the normalized
    /// log units the fit runs on: 0 for an exact match, about 1.4 for
    /// frames with nothing in common.
    ///
    /// A root mean square, with what that implies: one wild sample
    /// carries into it. A photosite reading a billion times the white
    /// level takes this from 0.002 to 0.18 on a half-megapixel frame,
    /// while leaving the transform where it was, because a single
    /// pixel has to be `residual * sqrt(pixels)` deviations out to
    /// matter and on a 24-megapixel frame it never is. A poor residual
    /// under a transform that looks reasonable is a reason to look at
    /// the frames, not only at the fit.
    pub residual: f32,
    /// Fraction of the reference that landed inside the moving frame.
    pub overlap: f32,
    /// Pyramid levels built.
    pub levels: usize,
    /// The finest level the fit actually descended to, which is
    /// [`Options::finest_level`] clamped to the pyramid's depth.
    pub finest: usize,
    /// The coarsest level's size.
    pub coarsest: (usize, usize),
    /// Iterations over all levels.
    pub iterations: usize,
    /// Whether the finest level stopped because the step had got small
    /// or the error had stopped falling, rather than because it ran
    /// out of iterations.
    ///
    /// This is a stopping criterion and not a verdict. Gauss-Newton
    /// stops just as contentedly at the bottom of the wrong valley: a
    /// shift past what the pyramid can capture comes back converged,
    /// with most of the frame overlapping, and entirely wrong.
    /// [`Fit::aligned`] is the verdict; this says only that no more
    /// iterations would have helped.
    pub converged: bool,
}

/// The residual under which [`Fit::aligned`] believes a fit.
///
/// The scale is the fit's own: the deviation of the difference between
/// two unit-deviation planes. Zero is an exact match; about 1.4 is two
/// pictures with nothing in common. Measured, a frame laid on a warped
/// copy of itself comes in between 0.002 and 0.03 — the upper end
/// being a real 45-megapixel pair, where eight-bit quantization and
/// clipped highlights are the difference — and a fit that walked into
/// the wrong valley comes in above 0.5. A twentieth sits between the
/// two with a decade of room either side.
pub const ALIGNED_RESIDUAL: f32 = 0.05;

impl<T> Fit<T> {
    /// Whether to use this transform.
    ///
    /// The one thing a caller has to check: the residual is under
    /// [`ALIGNED_RESIDUAL`]. A fit that fails this is not a rough
    /// alignment to be refined, it is an alignment that was not found,
    /// and a stack should drop the frame or ask for a guess
    /// ([`fit_from`](super::fit_from)) rather than merge through it.
    ///
    /// What it does not promise is sub-pixel accuracy. It separates a
    /// fit that found the picture from one that went somewhere else,
    /// and a fit can sit just inside the threshold and still be a
    /// pixel out — a single level asked for a shift at the edge of
    /// what it can capture managed 1.4 px at a residual of 0.043. Only
    /// a residual near the floor, a few thousandths, says the frames
    /// are on top of each other to a fraction of a pixel.
    pub fn aligned(&self) -> bool {
        self.residual < ALIGNED_RESIDUAL
    }
}
