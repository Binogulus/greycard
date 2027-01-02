//! The fit itself, from the coarsest level of the pyramid down.

use super::level::{run_level, score};
use super::options::{Fit, Model, Options, Refine};
use super::phase::refine_by_phase;
use super::plane::{Plane, log_plane, moments, pyramid, standardized};
use super::transform::{Homography, Transform, Warp};
use crate::error::{Error, Result};

/// Fit the transform that takes `reference` coordinates to `moving`
/// coordinates, from the identity.
///
/// Both planes are the same `width`×`height` — stack frames from one
/// camera — and hold linear luminance; see the module's note on what
/// the fit actually runs on.
pub fn fit(
    reference: &[f32],
    moving: &[f32],
    width: usize,
    height: usize,
    options: &Options,
) -> Result<Fit> {
    fit_from(
        reference,
        moving,
        width,
        height,
        options,
        &Transform::IDENTITY,
    )
}

/// [`fit`], started from a transform already known roughly: the
/// previous frame's fit in a long stack, or a shift read off the
/// metadata.
pub fn fit_from(
    reference: &[f32],
    moving: &[f32],
    width: usize,
    height: usize,
    options: &Options,
    initial: &Transform,
) -> Result<Fit> {
    if options.model == Model::Homography {
        return Err(Error::Unsupported(
            "a homography is fitted by fit_homography_from".to_string(),
        ));
    }
    let (mut fit, finest) = fit_warp_keeping(reference, moving, width, height, options, initial)?;
    if options.refine == Refine::Phase {
        match refine_by_phase(
            reference,
            moving,
            width,
            height,
            options.model,
            &fit.transform,
        ) {
            Ok(phased) => {
                // The residual a caller gates on is the placing's it
                // gets, so it is scored again where the refinement put
                // the frame; the gradient fit's would vouch for a
                // transform that is no longer the answer. Scored on the
                // planes the fit itself ran on at its finest level.
                let at = phased.transform.at_scale(0.5f64.powi(finest.level as i32));
                let (residual, overlap) = residual_of(&finest.template, &finest.moved, &at);
                if overlap >= options.min_overlap {
                    log::debug!(
                        "register: refined by the phase in {} passes, {} patches agreeing to \
                         {:.3} px; residual {:.4} -> {residual:.4}",
                        phased.passes,
                        phased.patches,
                        phased.agreement.miss,
                        fit.residual
                    );
                    fit.transform = phased.transform;
                    fit.residual = residual;
                    fit.overlap = overlap;
                }
            }
            Err(why) => log::debug!("register: the phase refinement not used: {why:?}"),
        }
    }
    Ok(fit)
}

/// [`fit_from`] onto a [`Homography`], for frames a turn of the camera
/// put a keystone between: a panorama's neighbors, started from what
/// their features said. `options.model` may be any; the homography's
/// eight parameters are fitted only under [`Model::Homography`].
pub fn fit_homography_from(
    reference: &[f32],
    moving: &[f32],
    width: usize,
    height: usize,
    options: &Options,
    initial: &Homography,
) -> Result<Fit<Homography>> {
    fit_warp(reference, moving, width, height, options, initial)
}

fn fit_warp<W: Warp + std::fmt::Debug>(
    reference: &[f32],
    moving: &[f32],
    width: usize,
    height: usize,
    options: &Options,
    initial: &W,
) -> Result<Fit<W>> {
    fit_warp_keeping(reference, moving, width, height, options, initial).map(|(fit, _)| fit)
}

/// The standardized planes a fit ran on at its finest level, and that
/// level: what a later score of another transform over the same frames
/// is taken on, rather than built again from the luminance.
struct Finest {
    template: Plane,
    moved: Plane,
    level: usize,
}

/// [`fit_warp`], with the finest level's planes it scored its answer on.
fn fit_warp_keeping<W: Warp + std::fmt::Debug>(
    reference: &[f32],
    moving: &[f32],
    width: usize,
    height: usize,
    options: &Options,
    initial: &W,
) -> Result<(Fit<W>, Finest)> {
    if reference.len() != width * height || moving.len() != width * height {
        return Err(Error::Unsupported(format!(
            "registration wants two {width}x{height} planes, got {} and {}",
            reference.len(),
            moving.len()
        )));
    }
    if width < 3 || height < 3 {
        return Err(Error::NoFit(format!(
            "{width}x{height} is too small to fit"
        )));
    }
    if initial.inverse().is_none() {
        return Err(Error::NoFit(format!(
            "the transform to start from is singular: {initial:?}"
        )));
    }

    let mut a = pyramid(
        log_plane(reference, options.floor_stops),
        width,
        height,
        options,
    );
    let mut b = pyramid(
        log_plane(moving, options.floor_stops),
        width,
        height,
        options,
    );
    let levels = a.len();
    let finest = options.finest_level.min(levels - 1);

    // Level coordinates are the full-resolution ones halved per level:
    // the decimation keeps every other sample, so level l's pixel i is
    // level 0's pixel i * 2^l, with no half-pixel offset to carry.
    let mut t = initial.at_scale(0.5f64.powi((levels - 1) as i32));
    let mut iterations = 0;
    let mut converged = false;
    // The finest level's standardized planes, kept so the score at the
    // end does not build them a second time.
    let mut finest_planes = None;

    for level in (finest..levels).rev() {
        if level < levels - 1 {
            t = t.at_scale(2.0);
        }
        let (reference_mean, contrast) = moments(&a[level]);
        let (moving_mean, moving_contrast) = moments(&b[level]);
        if !contrast.is_finite()
            || !moving_contrast.is_finite()
            || (contrast as f32) < options.min_contrast
            || (moving_contrast as f32) < options.min_contrast
        {
            if level == finest {
                return Err(Error::NoFit(format!(
                    "the frames vary by {contrast:.2e} and {moving_contrast:.2e} stops: nothing to fit"
                )));
            }
            // A level too blurred to say anything is skipped, not failed.
            continue;
        }
        // In the level's own place: the finest is a third of what the
        // fit holds, and nothing reads a level again.
        let template = standardized(&mut a[level], reference_mean, contrast);
        let moved = standardized(&mut b[level], moving_mean, contrast);
        let step = run_level(&template, &moved, t, options);
        t = step.transform;
        iterations += step.iterations;
        if level == finest {
            converged = step.converged;
            finest_planes = Some((template, moved));
        }
    }

    let (template, moved) = match finest_planes {
        Some(planes) => planes,
        // Only if the finest level was skipped, which cannot happen:
        // a skipped finest level is the error above.
        None => {
            return Err(Error::NoFit(
                "the finest level had nothing to fit".to_string(),
            ));
        }
    };
    let (residual, overlap) = residual_of(&template, &moved, &t);
    if overlap < options.min_overlap {
        return Err(Error::NoFit(format!(
            "the frames overlap over {:.0}% of the reference, under the {:.0}% asked for",
            overlap * 100.0,
            options.min_overlap * 100.0
        )));
    }

    Ok((
        Fit {
            transform: t.at_scale(2f64.powi(finest as i32)),
            residual,
            overlap,
            levels,
            finest,
            coarsest: (a[levels - 1].width, a[levels - 1].height),
            iterations,
            converged,
        },
        Finest {
            template,
            moved,
            level: finest,
        },
    ))
}

/// The residual of `moved` under `t` against `template`, and the share
/// of the template's interior the warped samples reached: the deviation
/// of the error over the overlap, its mean taken out.
fn residual_of<W: Warp>(template: &Plane, moved: &Plane, t: &W) -> (f32, f32) {
    let scored = score(template, moved, t);
    let countable = ((template.width - 2) * (template.height - 2)) as f32;
    let overlap = scored.count as f32 / countable;
    let count = scored.count.max(1) as f64;
    let variance = (scored.sse - scored.error_sum * scored.error_sum / count) / count;
    (variance.max(0.0).sqrt() as f32, overlap)
}
