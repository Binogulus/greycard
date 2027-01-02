//! Registration: the transform that puts one frame on top of another.
//!
//! Frames in a stack — a handheld bracket, a focus stack, the
//! refinement pass of a panorama — differ by a small transform: a
//! shift, a little rotation, a magnification the focus breathing
//! changed. This fits that transform directly from the pixels, by
//! inverse-compositional Lucas-Kanade over a Gaussian pyramid, with no
//! feature detection and no correspondences. Coarse levels catch the
//! large part of the motion, fine levels settle the fraction of a
//! pixel.
//!
//! Written from Baker and Matthews, "Lucas-Kanade 20 Years On: A
//! Unifying Framework" (IJCV 56(3), 2004), §3.2: the update is
//! computed on the template, so the Jacobian is taken once, on the
//! template, at the identity, instead of on the moving frame at every
//! step. What is not saved is the Hessian. The textbook
//! inverse-compositional algorithm inverts it once per level; here it
//! is accumulated again every iteration, because the pixels that go
//! into it are the ones that land inside the moving frame, and which
//! those are changes as the warp does. Holding a stale Hessian over a
//! changing pixel set is what makes a partly overlapping pair
//! converge to the wrong place, so the pass stays.
//!
//! Nothing here is ported from another project.
//!
//! **Exposure.** A bracket's frames differ by stops, which an ordinary
//! sum-of-squares fit reads as motion. So the fit does not run on the
//! luminance, it runs on the log of it, and three things then make it
//! blind to the difference.
//!
//! Each pyramid level has its own mean taken off. A frame one stop
//! darker is, in the log, the same picture minus one — an additive
//! constant, which the mean removes exactly, and exactly at every
//! level, because a constant survives a blur and a decimation
//! unchanged.
//!
//! The log's dark floor is set from each frame's own median rather
//! than at an absolute value ([`Options::floor_stops`]), so it lands
//! on the same scene luminance in both frames and the difference stays
//! constant down there too.
//!
//! And whatever offset is left — the mean is taken over the whole
//! frame, but two frames only mostly overlap — is eliminated from the
//! normal equations rather than solved for, which is the Schur
//! complement of a brightness parameter the fit never has to carry.
//!
//! What is *not* per-frame is the deviation the levels are divided by:
//! that is the reference's, for both. Dividing each frame by its own
//! would put a gain between them wherever their content differs, at
//! the edge a shift brings in or under one frame's vignetting, and a
//! gain is a mismatch the fit pays for with motion. One shared divisor
//! is only a change of units.
//!
//! **What a caller gets.** [`Fit::residual`] is the root-mean-square
//! difference over the overlap in those normalized units: 0 for an
//! exact match, about 1.4 for two frames with nothing in common (two
//! unit-deviation planes that do not correlate). That is the number
//! that separates a good fit from a failed one, and
//! [`Fit::aligned`] applies the threshold so a caller has one thing
//! to look at. [`Fit::converged`] is not that thing: it says the
//! iteration stopped moving, which a fit that walked into the wrong
//! valley also does. A frame with no structure to fit — a blank sky,
//! a lens cap — is not given a confident transform at all: it comes
//! back as an error.
//!
//! **How far it reaches.** Cold, from the identity, the pyramid finds
//! a shift of about a seventh of the frame's width. Measured on the
//! synthetic texture at three frame sizes, it holds at fifteen percent
//! of the width and is gone by eighteen; one level alone holds under a
//! tenth, which is what the pyramid is there to buy. A seventh of a
//! 6000-pixel frame is 850 pixels, far more than a handheld bracket
//! produces.
//!
//! It is a fraction of the width rather than a number of pixels
//! because the coarsest level is a fixed size
//! ([`Options::min_side`]): what a level can capture is set by the
//! size of the detail in it, and every doubling on the way down
//! multiplies that by two. Which is also why the pyramid must be
//! allowed to run out at `min_side` and not at
//! [`Options::max_levels`] — a cap that bites first costs reach on
//! exactly the largest sensors, so the default is set high enough not
//! to. A frame with no large structure, or one whose overlap is
//! partial, reaches less; a caller who knows roughly where the frame
//! went should say so with [`fit_from`] rather than reach further.
//!
//! **What it does not do.** There is no robust weighting in the normal
//! equations: every pixel in the overlap counts the same, so a moving
//! subject, a specular flare or a bright speck pulls on the fit in
//! proportion to its gradient. Only the log's floor is defended
//! against outliers, and only so that one hot photosite cannot black
//! out the rest of the picture. Deghosting and per-pixel flow belong
//! to the merge, not here.
//!
//! Everything here is CPU and single-image; a stack is a one-off, not
//! a viewport concern.

mod fitting;
mod level;
mod options;
mod phase;
mod plane;
#[cfg(test)]
mod tests;
mod transform;
mod warp;

pub use fitting::{fit, fit_from, fit_homography_from};
pub use options::{ALIGNED_RESIDUAL, Fit, Model, Options, Refine};
#[cfg(test)]
pub(crate) use phase::refine_by_phase_within;
pub use phase::{
    Agreement, PHASE_EFFECTIVE_LEAST, PHASE_MISS_MOST, PHASE_PLAIN_MOST, Phased, Unrefined,
    refine_by_phase,
};
pub(crate) use plane::log_plane;
pub use plane::{camera_luminance, luminance};
pub use transform::{Homography, Transform};
pub use warp::{
    Edge, Kernel, clamp_samples, sample_range, warp_camera_image, warp_image, warp_plane,
    warp_samples,
};
