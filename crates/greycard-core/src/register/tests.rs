use super::phase::{Shift, refused, transform_of_shifts};
use super::plane::LUMA;
use super::*;
use crate::error::Error;
use crate::image::{CameraImage, WorkingImage};
use rayon::prelude::*;

/// A lattice value at `(ix, iy)`, 0 to 1: the texture's
/// randomness, from the coordinates alone, so every run and every
/// level sees the same picture.
fn lattice(ix: i64, iy: i64) -> f64 {
    let mut h = (ix as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((iy as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F));
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 32;
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Value noise on a lattice of `cell` pixels, smoothstepped so it
/// has a gradient everywhere.
fn octave(x: f64, y: f64, cell: f64) -> f64 {
    let (gx, gy) = (x / cell, y / cell);
    let (i, j) = (gx.floor(), gy.floor());
    let (fx, fy) = (gx - i, gy - j);
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (ease(fx), ease(fy));
    let (i, j) = (i as i64, j as i64);
    let a = lattice(i, j) + sx * (lattice(i + 1, j) - lattice(i, j));
    let b = lattice(i, j + 1) + sx * (lattice(i + 1, j + 1) - lattice(i, j + 1));
    a + sy * (b - a)
}

/// A texture with structure at five scales, from about 160 pixels
/// down to ten, aperiodic at every one of them, its octaves
/// falling off slowly enough that the finest carries most of the
/// gradient.
///
/// All three properties are the point. No period, so a coarse
/// level cannot mistake one feature for the next. Fine detail
/// dominating, so the full-resolution fit has the narrow capture
/// range a real frame gives it and the pyramid has something to
/// do. And nothing under about ten pixels, because a texture with
/// energy at the sampling limit is resampled differently on two
/// grids that are not parallel, which is a mismatch no transform
/// can take out and would be measured here as the fit's error.
/// Always positive, so it stands in for a linear luminance.
fn texture(x: f64, y: f64) -> f32 {
    let mut v = 0.6;
    let mut amplitude = 0.35;
    let mut cell = 160.0;
    for _ in 0..5 {
        v += amplitude * (octave(x, y, cell) - 0.5);
        amplitude *= 0.85;
        cell /= 2.0;
    }
    v as f32
}

/// The texture on a grid, each sample the mean over the pixel's
/// own footprint, three by three, as a sensor integrates over its
/// photosites.
fn plane_of(width: usize, height: usize, f: impl Fn(f64, f64) -> f32 + Sync) -> Vec<f32> {
    const OFFSETS: [f64; 3] = [-1.0 / 3.0, 0.0, 1.0 / 3.0];
    (0..width * height)
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((k % width) as f64, (k / width) as f64);
            let mut sum = 0.0;
            for dy in OFFSETS {
                for dx in OFFSETS {
                    sum += f(x + dx, y + dy);
                }
            }
            sum / 9.0
        })
        .collect()
}

/// The reference frame: the texture on the grid.
fn reference(width: usize, height: usize) -> Vec<f32> {
    plane_of(width, height, texture)
}

/// The frame whose fit against [`reference`] is `t`, taken from
/// the texture itself rather than resampled from the reference, so
/// what the tests measure is the fit and not an interpolation.
fn moved(width: usize, height: usize, t: &Transform) -> Vec<f32> {
    let back = t.inverse().expect("an invertible truth");
    plane_of(width, height, |x, y| {
        let (u, v) = back.apply(x, y);
        texture(u, v)
    })
}

fn middle(width: usize, height: usize) -> [f64; 2] {
    [(width - 1) as f64 / 2.0, (height - 1) as f64 / 2.0]
}

/// A shear and two scales about the frame's middle, with a shift.
fn affine_truth(width: usize, height: usize) -> Transform {
    let about = middle(width, height);
    let linear = Transform {
        m: [1.006, 0.013, 0.0, -0.009, 0.994, 0.0],
    };
    Transform::translation(about[0] + 3.5, about[1] - 2.25)
        .compose(&linear)
        .compose(&Transform::translation(-about[0], -about[1]))
}

/// How far a fit is from the truth, in pixels, at the worst corner.
fn error(fit: &Fit, truth: &Transform, width: usize, height: usize) -> f64 {
    truth.corner_distance(&fit.transform, width, height)
}

#[test]
fn the_transform_composes_and_inverts() {
    let a = Transform::similarity(1.3, 0.4, [10.0, -3.0], [2.0, 5.0]);
    let b = Transform {
        m: [0.9, 0.05, -4.0, -0.02, 1.1, 7.0],
    };
    let round = a.compose(&a.inverse().expect("invertible"));
    assert!(round.corner_distance(&Transform::IDENTITY, 100, 100) < 1e-9);
    // Composition is application in order: a after b.
    let (x, y) = (13.0, -7.0);
    let (bx, by) = b.apply(x, y);
    let (abx, aby) = a.apply(bx, by);
    let (cx, cy) = a.compose(&b).apply(x, y);
    assert!((abx - cx).abs() < 1e-9 && (aby - cy).abs() < 1e-9);
    // A similarity reports back the scale and angle it was built from.
    assert!((a.scale() - 1.3).abs() < 1e-12);
    assert!((a.rotation() - 0.4).abs() < 1e-12);
    // The same transform in half-resolution coordinates takes a
    // point to half of where it did.
    let (ax, ay) = a.apply(x, y);
    let (hx, hy) = a.at_scale(0.5).apply(x / 2.0, y / 2.0);
    assert!((hx - ax / 2.0).abs() < 1e-9 && (hy - ay / 2.0).abs() < 1e-9);
    // A singular transform has no inverse rather than an infinity.
    assert!(
        Transform {
            m: [1.0, 2.0, 0.0, 2.0, 4.0, 0.0]
        }
        .inverse()
        .is_none()
    );
}

/// A keystone (a turn of the camera about the lens, seen on a
/// plane) with a shift: the homography fit takes it out to a few
/// hundredths of a pixel from the features' rough start; the affine
/// fit, from the same start, cannot.
#[test]
fn a_homography_takes_out_a_keystone() {
    let (w, h) = (512usize, 384usize);
    let about = middle(w, h);
    let keystone = Homography {
        m: [1.0, 0.01, 0.0, -0.004, 1.0, 0.0, 1.2e-4, -6e-5, 1.0],
    };
    let truth = Homography::from(Transform::translation(about[0] + 6.5, about[1] - 3.25))
        .compose(&keystone)
        .compose(&Homography::from(Transform::translation(
            -about[0], -about[1],
        )));
    let r = reference(w, h);
    let back = truth.inverse().unwrap();
    let m = plane_of(w, h, |x, y| {
        let (u, v) = back.apply(x, y);
        texture(u, v)
    });
    // What features would start from: a pixel out at the corners.
    let start = Homography::from(Transform::translation(7.2, -2.6))
        .compose(&truth.compose(&Homography::from(Transform::translation(-7.0, 3.0))));
    let homography = Options {
        model: Model::Homography,
        max_levels: 3,
        ..Options::default()
    };
    let got = fit_homography_from(&r, &m, w, h, &homography, &start).expect("a fit");
    let e = truth.corner_distance(&got.transform, w, h);
    assert!(e < 0.05, "{e} px, residual {}", got.residual);
    assert!(got.residual < 0.01, "residual {}", got.residual);

    // The affine, from the shift: half a pixel and more off at a
    // corner, however it is fitted.
    let affine = Options {
        model: Model::Affine,
        ..Options::default()
    };
    let got = fit_from(&r, &m, w, h, &affine, &Transform::translation(6.5, -3.25)).expect("a fit");
    let e = truth.corner_distance(&Homography::from(got.transform), w, h);
    assert!(e > 0.5, "{e} px");
    // And the affine entry point refuses the homography's model.
    assert!(fit(&r, &m, w, h, &homography).is_err());
}

#[test]
fn the_homography_composes_inverts_and_scales() {
    let a = Homography {
        m: [1.1, 0.05, 3.0, -0.02, 0.95, -4.0, 1e-4, 2e-4, 1.0],
    };
    let round = a.compose(&a.inverse().unwrap());
    assert!(round.corner_distance(&Homography::IDENTITY, 100, 100) < 1e-9);
    let (x, y) = (30.0, 17.0);
    let (ax, ay) = a.apply(x, y);
    let (hx, hy) = a.at_scale(0.5).apply(x / 2.0, y / 2.0);
    assert!((hx - ax / 2.0).abs() < 1e-9 && (hy - ay / 2.0).abs() < 1e-9);
    // Between pixel centers at halves and indices.
    let (sx, sy) = a.shifted(-0.5).apply(x - 0.5, y - 0.5);
    assert!((sx - (ax - 0.5)).abs() < 1e-9 && (sy - (ay - 0.5)).abs() < 1e-9);
}

#[test]
fn recovers_a_sub_pixel_translation() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::translation(7.35, -4.2);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    for model in [Model::Translation, Model::Similarity, Model::Affine] {
        let options = Options {
            model,
            ..Options::default()
        };
        let got = fit(&r, &m, w, h, &options).expect("a fit");
        let e = error(&got, &truth, w, h);
        assert!(e < 0.02, "{model}: {e} px, residual {}", got.residual);
        assert!(got.residual < 0.01, "{model}: residual {}", got.residual);
        assert!(got.converged, "{model} ran out of iterations");
    }
}

#[test]
fn recovers_a_rotation_and_a_scale() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::similarity(1.03, 3.0f64.to_radians(), middle(w, h), [5.0, -2.5]);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    let e = error(&got, &truth, w, h);
    assert!(e < 0.02, "{e} px, residual {}", got.residual);
    assert!((got.transform.scale() - 1.03).abs() < 1e-4, "{got:?}");
    assert!(
        (got.transform.rotation().to_degrees() - 3.0).abs() < 2e-3,
        "{got:?}"
    );
}

#[test]
fn recovers_an_affine_a_similarity_cannot() {
    let (w, h) = (512usize, 384usize);
    let truth = affine_truth(w, h);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let options = Options {
        model: Model::Affine,
        ..Options::default()
    };
    let got = fit(&r, &m, w, h, &options).expect("a fit");
    let e = error(&got, &truth, w, h);
    // A fifth of a pixel, against a few thousandths for a
    // translation or a rotation: a shear of over a percent
    // resamples the two frames differently enough that the best
    // sum of squares is not quite at the truth. It is the
    // resampling's error and not the fit's — the same answer comes
    // back from the truth as a starting point, and from a single
    // level with no pyramid at all.
    assert!(e < 0.5, "{e} px, residual {}", got.residual);
    // Both halves of that claim, since they are what separates a
    // resampling bias from a wrong Jacobian: starting from the
    // truth lands in the same place, and so does a single level
    // with no pyramid under it.
    let warm = fit_from(&r, &m, w, h, &options, &truth).expect("a fit");
    assert!(
        warm.transform.corner_distance(&got.transform, w, h) < 0.02,
        "cold {:?} warm {:?}",
        got.transform,
        warm.transform
    );
    let alone = Options {
        max_levels: 1,
        ..options
    };
    let one = fit_from(&r, &m, w, h, &alone, &truth).expect("a fit");
    assert!(
        one.transform.corner_distance(&got.transform, w, h) < 0.02,
        "pyramid {:?} one level {:?}",
        got.transform,
        one.transform
    );
    // The similarity has no shear to give, and says so in its
    // residual as well as in its answer.
    let similarity = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    assert!(
        error(&similarity, &truth, w, h) > 5.0 * e,
        "the similarity did nearly as well as the affine"
    );
    assert!(
        similarity.residual > 3.0 * got.residual,
        "affine {} similarity {}",
        got.residual,
        similarity.residual
    );
}

#[test]
fn stops_of_exposure_do_not_move_the_fit() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::similarity(1.01, 1.5f64.to_radians(), middle(w, h), [4.4, 2.2]);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let even = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    for (name, gain) in [
        ("a stop down", 0.5f32),
        ("a stop up", 2.0),
        ("three down", 0.125),
    ] {
        let frame: Vec<f32> = m.iter().map(|v| v * gain).collect();
        let got = fit(&r, &frame, w, h, &Options::default()).expect("a fit");
        let e = error(&got, &truth, w, h);
        assert!(e < 0.02, "{name}: {e} px, residual {}", got.residual);
        // And it is the same fit, not merely a good one: a stop is
        // an additive constant in the log, which the mean takes
        // off and the eliminated offset mops up after it.
        let apart = got.transform.corner_distance(&even.transform, w, h);
        assert!(
            apart < 1e-4,
            "{name}: {apart} px from the even-exposure fit"
        );
    }
}

#[test]
fn a_shift_past_the_finest_levels_reach_needs_the_pyramid() {
    // Twelve percent of the width. One level holds under a tenth
    // and is nowhere near this; the pyramid holds to fifteen
    // percent, so both sides of the comparison have room.
    let (w, h) = (768usize, 576usize);
    let truth = Transform::translation(73.7, -55.3);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let full = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    assert!(error(&full, &truth, w, h) < 0.05, "{:?}", full.transform);
    assert!(full.aligned(), "residual {}", full.residual);
    let alone = Options {
        max_levels: 1,
        ..Options::default()
    };
    let one = fit(&r, &m, w, h, &alone).expect("a fit of sorts");
    assert!(
        error(&one, &truth, w, h) > 20.0,
        "one level found it after all: {one:?}"
    );
    // And a caller can tell the two apart without knowing the
    // truth — but only by the residual, which is what
    // [`Fit::aligned`] looks at.
    assert!(!one.aligned(), "residual {}", one.residual);
    assert!(
        one.residual > 10.0 * full.residual,
        "good {} bad {}",
        full.residual,
        one.residual
    );
}

#[test]
fn a_converged_fit_can_still_be_the_wrong_answer() {
    // Why `converged` is not the thing to check. Asked for a shift
    // of twenty-eight percent of the width, well past what the
    // pyramid can capture, the fit walks into another valley,
    // settles there to its own satisfaction, and reports two
    // thirds of the frame overlapping. Only the residual says what
    // happened.
    let (w, h) = (512usize, 384usize);
    let truth = Transform::translation(114.7, -86.0);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let got = fit(&r, &m, w, h, &Options::default()).expect("a fit of sorts");
    assert!(error(&got, &truth, w, h) > 50.0, "{got:?}");
    assert!(
        got.converged && got.overlap > 0.5,
        "the hazard this guards has gone away: {got:?}"
    );
    assert!(!got.aligned(), "residual {}", got.residual);
}

#[test]
fn the_pyramid_reaches_a_tenth_of_the_frames_width() {
    // What the module doc promises, at two frame shapes. The
    // measured limit is half again this; twelve percent is the
    // number with margin under it.
    for (w, h) in [(512usize, 384usize), (768, 576)] {
        let r = reference(w, h);
        let shift = 0.12 * w as f64;
        for direction in [(0.8, -0.6), (-0.6, 0.8), (1.0, 0.0)] {
            let truth = Transform::translation(shift * direction.0, shift * direction.1);
            let m = moved(w, h, &truth);
            let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
            let e = error(&got, &truth, w, h);
            // A fifth of a pixel: this test is about reach, and a
            // shift near the edge of it lands on the picture
            // rather than dead on the pixel. The accuracy tests
            // ask for thousandths, from shifts well inside.
            assert!(
                e < 0.2 && got.aligned(),
                "{w}x{h} shifted {shift:.0} px by {direction:?}: {e} px, \
                 residual {}",
                got.residual
            );
        }
    }
}

#[test]
fn an_infinity_in_a_frame_does_not_pass_for_an_alignment() {
    // Before the log took its floor from a median and skipped what
    // has no log, one non-finite sample took the mean to infinity,
    // the floor with it, and every sample to the floor: two flat
    // planes, a singular system, and a clean identity with a
    // residual of zero over all of the frame — a failure wearing
    // the face of a perfect fit.
    let (w, h) = (512usize, 384usize);
    let truth = Transform::translation(7.35, -4.2);
    let mut r = reference(w, h);
    let mut m = moved(w, h, &truth);
    for (name, poison) in [
        ("an infinity", f32::INFINITY),
        ("a negative infinity", f32::NEG_INFINITY),
        ("a NaN", f32::NAN),
    ] {
        let (was_r, was_m) = (r[100 * w + 100], m[200 * w + 300]);
        r[100 * w + 100] = poison;
        m[200 * w + 300] = poison;
        let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
        // One bad sample is one dark speck, and the fit is the
        // same fit.
        let e = error(&got, &truth, w, h);
        assert!(e < 0.02, "{name}: {e} px, residual {}", got.residual);
        assert!(got.aligned(), "{name}: residual {}", got.residual);
        assert!(got.residual > 0.0, "{name}: a residual of exactly zero");
        r[100 * w + 100] = was_r;
        m[200 * w + 300] = was_m;
    }
    // A frame that is nothing but infinities has no log at all,
    // and is refused rather than fitted.
    let all_bad = vec![f32::INFINITY; w * h];
    let err = fit(&r, &all_bad, w, h, &Options::default()).expect_err("no fit");
    assert!(matches!(err, Error::NoFit(_)), "{err}");
}

#[test]
fn a_hot_photosite_does_not_move_the_fit() {
    // A single sample a billion times the white level. With the
    // log's floor taken from the mean this moved the fit 0.78 px
    // and the residual to 0.18; from the median it does neither.
    let (w, h) = (512usize, 384usize);
    let truth = Transform::translation(7.35, -4.2);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let clean = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    let mut hot = r.clone();
    hot[137 * w + 251] = 1e9;
    let got = fit(&hot, &m, w, h, &Options::default()).expect("a fit");
    let e = error(&got, &truth, w, h);
    assert!(e < 0.05, "{e} px, residual {}", got.residual);
    // The residual is another matter, and this is the record of
    // it: a root mean square over half a megapixel, with one
    // sample thirty stops out, goes from 0.002 to about 0.18 —
    // enough to fail `aligned` on a fit that is in fact exact.
    // Nothing here defends against that except the frame being
    // large: the same pixel in 24 megapixels moves the residual by
    // a fiftieth as much. A caller seeing a poor residual under a
    // sane transform should look at its inputs.
    assert!(got.residual > clean.residual, "{got:?}");
    assert!(got.residual < 0.3, "{got:?}");
}

#[test]
fn a_warp_with_nothing_to_warp_is_empty_rather_than_a_panic() {
    let src = vec![1.0f32, 2.0, 3.0, 4.0];
    let t = Transform::translation(1.0, 1.0);
    // No output asked for.
    assert!(warp_plane(&src, 2, 2, 0, 5, &t, Edge::Clamp, Kernel::Bilinear).is_empty());
    assert!(warp_plane(&src, 2, 2, 5, 0, &t, Edge::Clamp, Kernel::Bilinear).is_empty());
    // Nothing to sample: every output pixel is outside.
    assert_eq!(
        warp_plane(&[], 0, 0, 2, 2, &t, Edge::Fill(-3.0), Kernel::Bilinear),
        vec![-3.0; 4]
    );
    assert_eq!(
        warp_plane(&[], 0, 0, 2, 2, &t, Edge::Clamp, Kernel::Bilinear),
        vec![0.0; 4]
    );
    let empty = WorkingImage::new(0, 0);
    assert!(
        warp_image(&empty, &t, Edge::Clamp, Kernel::Bilinear)
            .data
            .is_empty()
    );
    // And a frame with no corners is one point.
    assert_eq!(t.corner_distance(&Transform::IDENTITY, 0, 0), 2.0f64.sqrt());
}

#[test]
fn a_singular_start_is_refused() {
    let (w, h) = (256usize, 256usize);
    let r = reference(w, h);
    let flat = Transform {
        m: [1.0, 2.0, 0.0, 2.0, 4.0, 0.0],
    };
    let err = fit_from(&r, &r, w, h, &Options::default(), &flat).expect_err("no fit");
    assert!(matches!(err, Error::NoFit(_)), "{err}");
}

#[test]
fn the_options_that_are_clamped_are_reported() {
    let (w, h) = (512usize, 384usize);
    let r = reference(w, h);
    let m = moved(w, h, &Transform::translation(3.0, -2.0));
    // A pyramid deeper than the frame allows, a finest level under
    // the coarsest, and no iterations: all clamped, and the fit
    // says what it ran with.
    let options = Options {
        max_levels: 99,
        finest_level: 99,
        max_iterations: 0,
        min_side: 0,
        ..Options::default()
    };
    let got = fit(&r, &m, w, h, &options).expect("a fit");
    assert_eq!(got.finest, got.levels - 1);
    assert!(got.levels > 1 && got.levels < 99);
    // The default descends to full resolution and says so.
    let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    assert_eq!(got.finest, 0);
}

#[test]
fn a_flat_frame_is_a_failure_not_a_transform() {
    let (w, h) = (256usize, 256usize);
    let flat = vec![0.4f32; w * h];
    let err = fit(&flat, &flat, w, h, &Options::default()).expect_err("no fit");
    assert!(matches!(err, Error::NoFit(_)), "{err}");
    // A frame flat but for a whisper of dither is the same answer:
    // there is nothing in it to fit.
    let dithered: Vec<f32> = (0..w * h)
        .map(|k| 0.4 + ((k * 2654435761usize) % 17) as f32 * 1e-8)
        .collect();
    let err = fit(&dithered, &flat, w, h, &Options::default()).expect_err("no fit");
    assert!(matches!(err, Error::NoFit(_)), "{err}");
    // A textured reference against a blank frame fails too, rather
    // than reporting a confident transform onto nothing.
    let err = fit(&reference(w, h), &flat, w, h, &Options::default()).expect_err("no fit");
    assert!(matches!(err, Error::NoFit(_)), "{err}");
    // Frames too small to hold a pyramid level, and planes that
    // are not the size they say, are refused rather than indexed.
    assert!(fit(&[0.0; 4], &[0.0; 4], 2, 2, &Options::default()).is_err());
    assert!(fit(&[0.0; 4], &[0.0; 9], 3, 3, &Options::default()).is_err());
}

#[test]
fn unrelated_frames_leave_a_residual_a_caller_can_see() {
    let (w, h) = (512usize, 384usize);
    let r = reference(w, h);
    // A different picture: the same texture read from somewhere
    // else entirely, and turned.
    let other = plane_of(w, h, |x, y| texture(4000.0 - y, 7000.0 + x));
    let poor = fit(&r, &other, w, h, &Options::default()).expect("some fit");
    assert!(poor.residual > 0.5, "{}", poor.residual);
    let truth = Transform::translation(3.5, 1.25);
    let honest = fit(&r, &moved(w, h, &truth), w, h, &Options::default()).expect("a fit");
    assert!(honest.residual < 0.02, "{}", honest.residual);
}

#[test]
fn a_warp_reproduces_a_ramp_exactly() {
    // Bilinear resampling is exact on a plane linear in x and y, so
    // the warp can be held to the arithmetic rather than a tolerance.
    let (w, h) = (64usize, 48usize);
    let ramp = plane_of(w, h, |x, y| (0.25 * x + 0.5 * y + 3.0) as f32);
    let t = Transform::similarity(0.9, 0.3, [20.0, 20.0], [4.0, -2.0]);
    let out = warp_plane(
        &ramp,
        w,
        h,
        w,
        h,
        &t,
        Edge::Fill(f32::NAN),
        Kernel::Bilinear,
    );
    let mut checked = 0;
    for y in 0..h {
        for x in 0..w {
            let v = out[y * w + x];
            if v.is_nan() {
                continue;
            }
            let (u, vv) = t.apply(x as f64, y as f64);
            let want = 0.25 * u + 0.5 * vv + 3.0;
            assert!((v as f64 - want).abs() < 2e-5, "{x},{y}: {v} want {want}");
            checked += 1;
        }
    }
    assert!(checked > w * h / 2, "the warp landed almost nowhere");
}

#[test]
fn a_warp_fills_or_clamps_outside_the_frame() {
    let (w, h) = (16usize, 16usize);
    let src = plane_of(w, h, |x, y| (x + y) as f32);
    let away = Transform::translation(-100.0, 0.0);
    let filled = warp_plane(&src, w, h, w, h, &away, Edge::Fill(-1.0), Kernel::Bilinear);
    assert!(filled.iter().all(|v| *v == -1.0));
    let clamped = warp_plane(&src, w, h, w, h, &away, Edge::Clamp, Kernel::Bilinear);
    assert!(clamped[0].abs() < 1e-6);
    assert!((clamped[5 * w] - 5.0).abs() < 1e-6);
}

#[test]
fn the_fit_warps_the_moving_frame_back_onto_the_reference() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::similarity(1.02, 2.0f64.to_radians(), middle(w, h), [6.0, -3.0]);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    // Over the interior, where the resampling has neighbors on
    // every side, the warped frame is the reference's own picture.
    let difference = |t: &Transform| {
        let aligned = warp_plane(&m, w, h, w, h, t, Edge::Clamp, Kernel::Bilinear);
        let mut sse = 0.0f64;
        let mut n = 0u32;
        for y in 24..h - 24 {
            for x in 24..w - 24 {
                sse += ((aligned[y * w + x] - r[y * w + x]) as f64).powi(2);
                n += 1;
            }
        }
        (sse / n as f64).sqrt()
    };
    let aligned = difference(&got.transform);
    // Half a pixel out is the scale the answer is measured
    // against: the alignment has to be several times better than
    // that, not merely small.
    let nudged = difference(&Transform::translation(0.5, 0.0).compose(&got.transform));
    assert!(
        aligned * 4.0 < nudged,
        "aligned {aligned}, half a pixel out {nudged}"
    );
    // And the inverse takes the reference the other way.
    let there = got.transform.inverse().expect("invertible");
    let back = warp_plane(&r, w, h, w, h, &there, Edge::Clamp, Kernel::Bilinear);
    let (cx, cy) = (w / 2, h / 2);
    assert!((back[cy * w + cx] - m[cy * w + cx]).abs() < 5e-3);
}

#[test]
fn a_resampled_frame_with_a_missing_border_still_fits() {
    // The moving frame made the way a real one arrives: resampled,
    // with nothing outside the original's edge.
    let (w, h) = (512usize, 384usize);
    let truth = Transform::similarity(1.015, 2.5f64.to_radians(), middle(w, h), [9.0, -6.0]);
    let r = reference(w, h);
    let m = warp_plane(
        &r,
        w,
        h,
        w,
        h,
        &truth.inverse().expect("invertible"),
        Edge::Clamp,
        Kernel::Bilinear,
    );
    let got = fit(&r, &m, w, h, &Options::default()).expect("a fit");
    let e = error(&got, &truth, w, h);
    assert!(e < 0.1, "{e} px, residual {}", got.residual);
    assert!(got.overlap > 0.9, "{}", got.overlap);
}

#[test]
fn stopping_short_of_full_resolution_costs_a_tenth_of_a_pixel() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::similarity(1.01, 1.0f64.to_radians(), middle(w, h), [5.0, -4.0]);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    let mut last = 0.0;
    for finest in [0usize, 1, 2] {
        let options = Options {
            finest_level: finest,
            ..Options::default()
        };
        let got = fit(&r, &m, w, h, &options).expect("a fit");
        let e = error(&got, &truth, w, h);
        assert!(e < 0.1, "at level {finest}: {e} px");
        assert!(e >= last, "level {finest} beat the finer level");
        last = e;
    }
}

#[test]
fn a_guess_saves_the_pyramid_the_journey() {
    let (w, h) = (512usize, 384usize);
    let truth = Transform::translation(51.2, -38.4);
    let r = reference(w, h);
    let m = moved(w, h, &truth);
    // A single level cannot find this shift cold; from a guess
    // twenty pixels out, it can.
    let alone = Options {
        max_levels: 1,
        ..Options::default()
    };
    let guess = Transform::translation(45.0, -30.0);
    let got = fit_from(&r, &m, w, h, &alone, &guess).expect("a fit");
    assert!(error(&got, &truth, w, h) < 0.05, "{got:?}");
}

#[test]
fn an_image_warps_its_channels_together() {
    let (w, h) = (32usize, 24usize);
    let mut image = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            image.data[i] = x as f32;
            image.data[i + 1] = y as f32;
            image.data[i + 2] = (x + y) as f32;
        }
    }
    let t = Transform::translation(2.0, 3.0);
    let out = warp_image(&image, &t, Edge::Clamp, Kernel::Bilinear);
    assert_eq!(out.pixel(5, 5), [7.0, 8.0, 15.0]);
    let camera = CameraImage::from_data(w, h, image.data.clone()).expect("a camera image");
    let out = warp_camera_image(&camera, &t, Edge::Clamp, Kernel::Bilinear);
    assert_eq!(out.pixel(5, 5), [7.0, 8.0, 15.0]);
}

#[test]
fn luminance_weights_the_channels() {
    let mut image = WorkingImage::new(2, 1);
    image.data.copy_from_slice(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    let l = luminance(&image);
    assert!((l[0] - LUMA[0]).abs() < 1e-6 && (l[1] - LUMA[1]).abs() < 1e-6);
    let camera = CameraImage::from_data(2, 1, image.data.clone()).expect("a camera image");
    let l = camera_luminance(&camera);
    assert!((l[0] - 0.25).abs() < 1e-6 && (l[1] - 0.5).abs() < 1e-6);
}

/// Not a check, a measurement: `cargo test --release -p
/// greycard-core -- --ignored --nocapture timing_at`.
#[test]
#[ignore = "a timing, not a test"]
fn timing_at_six_and_twenty_four_megapixels() {
    for (w, h) in [(3000usize, 2000usize), (6000, 4000)] {
        let r = reference(w, h);
        for model in [Model::Translation, Model::Similarity, Model::Affine] {
            // Each model is given a transform it can hold, so the
            // timings are of fits that converge.
            let truth = match model {
                Model::Translation => Transform::translation(12.0, -8.0),
                _ => Transform::similarity(1.004, 0.4f64.to_radians(), middle(w, h), [12.0, -8.0]),
            };
            let m = moved(w, h, &truth);
            // The first fit of a run pays for the pages of every
            // plane it allocates; that is not what is being timed.
            let _ = fit(&r, &m, w, h, &Options::default());
            for finest in [0usize, 1] {
                let options = Options {
                    model,
                    finest_level: finest,
                    ..Options::default()
                };
                let start = std::time::Instant::now();
                let got = fit(&r, &m, w, h, &options).expect("a fit");
                let took = start.elapsed();
                println!(
                    "{w}x{h} {model:>11} to level {finest}: {:>7.0} ms, {} levels down to \
                     {}x{}, {} iterations, residual {:.4}, error {:.4} px",
                    took.as_secs_f64() * 1000.0,
                    got.levels,
                    got.coarsest.0,
                    got.coarsest.1,
                    got.iterations,
                    got.residual,
                    error(&got, &truth, w, h),
                );
            }
        }
        // The first warp pays for the output's pages; the
        // second is the one worth printing.
        let m = moved(w, h, &Transform::translation(12.0, -8.0));
        let _ = warp_plane(
            &m,
            w,
            h,
            w,
            h,
            &Transform::IDENTITY,
            Edge::Clamp,
            Kernel::Bilinear,
        );
        let start = std::time::Instant::now();
        let warped = warp_plane(
            &m,
            w,
            h,
            w,
            h,
            &Transform::similarity(1.004, 0.4f64.to_radians(), middle(w, h), [12.0, -8.0]),
            Edge::Clamp,
            Kernel::Bilinear,
        );
        println!(
            "{w}x{h} warp of one plane: {:>7.0} ms ({} samples)",
            start.elapsed().as_secs_f64() * 1000.0,
            warped.len()
        );
    }
}

/// A grating across `x` of `f` cycles a pixel, its phase moved by
/// `shift` pixels, `w` by `h`.
fn grating(w: usize, h: usize, f: f64, shift: f64) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let x = (i % w) as f64 + shift;
            (0.5 + 0.4 * (std::f64::consts::TAU * f * x).sin()) as f32
        })
        .collect()
}

/// The amplitude of the grating of `f` in `plane` over its middle,
/// against the true one: the share of the contrast a warp kept.
fn kept(plane: &[f32], w: usize, h: usize, f: f64) -> f64 {
    let (mut s, mut c, mut n) = (0.0, 0.0, 0.0);
    for y in h / 4..3 * h / 4 {
        for x in 16..w - 16 {
            let a = std::f64::consts::TAU * f * x as f64;
            let v = f64::from(plane[y * w + x]) - 0.5;
            s += v * a.sin();
            c += v * a.cos();
            n += 1.0;
        }
    }
    2.0 * (s * s + c * c).sqrt() / n / 0.4
}

/// A grating drawn half a pixel off each way and warped back: the
/// contrast Lanczos-3 keeps at a quarter and a half of Nyquist
/// against bilinear's (which is `cos(pi f)` at a half-pixel phase),
/// and the ring a step makes under it, as a share of the step.
#[test]
fn lanczos_keeps_what_bilinear_softens_and_rings_a_little() {
    let (w, h) = (128usize, 32usize);
    let back = Transform::translation(0.5, 0.5);
    let mut said = Vec::new();
    for f in [0.125, 0.25] {
        let off = grating(w, h, f, -0.5);
        let k = |kernel| {
            kept(
                &warp_plane(&off, w, h, w, h, &back, Edge::Clamp, kernel),
                w,
                h,
                f,
            )
        };
        let (bilinear, lanczos) = (k(Kernel::Bilinear), k(Kernel::Lanczos3));
        said.push(format!(
            "at {f} cycles a pixel: bilinear keeps {bilinear:.3}, Lanczos-3 {lanczos:.3}"
        ));
        let cos = (std::f64::consts::PI * f).cos();
        assert!((bilinear - cos).abs() < 0.01, "{bilinear} against {cos}");
        // Lanczos-3's response rises a little over one below
        // half of Nyquist.
        assert!(lanczos > 0.97 && lanczos < 1.05, "{lanczos}");
    }
    // A step from 0.1 to 0.9, half a pixel off.
    let step: Vec<f32> = (0..w * h)
        .map(|i| if (i % w) < w / 2 { 0.1 } else { 0.9 })
        .collect();
    let out = warp_plane(&step, w, h, w, h, &back, Edge::Clamp, Kernel::Lanczos3);
    let (lo, hi) = out
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let ring = f64::from((hi - 0.9).max(0.1 - lo)) / 0.8;
    said.push(format!(
        "a hard step's ring under Lanczos-3: {:.2}% of the step",
        ring * 100.0
    ));
    // The same step as a lens draws it, over about a pixel.
    let soft: Vec<f32> = (0..w * h)
        .map(|i| {
            let d = (i % w) as f64 - (w / 2) as f64 + 0.5;
            (0.1 + 0.8 / (1.0 + (-d / 0.5).exp())) as f32
        })
        .collect();
    let out_soft = warp_plane(&soft, w, h, w, h, &back, Edge::Clamp, Kernel::Lanczos3);
    let (slo, shi) = out_soft
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let (tlo, thi) = sample_range(&soft);
    let soft_ring = f64::from((shi - thi).max(tlo - slo).max(0.0)) / 0.8;
    said.push(format!(
        "a soft step's ring under Lanczos-3: {:.2}% of the step",
        soft_ring * 100.0
    ));
    println!("{}", said.join("\n"));
    assert!(ring > 0.0 && ring < 0.15, "{ring}");
    assert!(soft_ring < 0.03, "{soft_ring}");
    // Held to the source's range, nothing is past it.
    let mut held = out.clone();
    clamp_samples(&mut held, sample_range(&step));
    assert!(held.iter().all(|v| (0.1..=0.9).contains(v)));
}

/// Lanczos-3 puts a flat picture back flat, an integer move exactly,
/// and an edge's fill where the point is outside.
#[test]
fn lanczos_is_flat_exact_on_the_grid_and_fills_outside() {
    let (w, h) = (40usize, 30usize);
    let flat = vec![0.37f32; w * h * 3];
    let t = Transform::similarity(1.01, 0.3f64.to_radians(), [20.0, 15.0], [0.3, -0.7]);
    let out = warp_samples(&flat, w, h, 3, &t, Edge::Clamp, Kernel::Lanczos3);
    assert!(out.iter().all(|v| (v - 0.37).abs() < 1e-5));
    let r = reference(w, h);
    let moved = warp_plane(
        &r,
        w,
        h,
        w,
        h,
        &Transform::translation(3.0, -2.0),
        Edge::Fill(f32::NAN),
        Kernel::Lanczos3,
    );
    for y in 0..h - 2 {
        for x in 0..w - 3 {
            if y < 2 {
                assert!(moved[y * w + x].is_nan());
                continue;
            }
            assert_eq!(moved[y * w + x], r[(y - 2) * w + x + 3]);
        }
    }
    let mut with_nan = vec![2.0f32, f32::NAN, -1.0, 5.0];
    assert_eq!(sample_range(&with_nan), (-1.0, 5.0));
    clamp_samples(&mut with_nan, (0.0, 3.0));
    assert_eq!(with_nan[0], 2.0);
    assert!(with_nan[1].is_nan());
    assert_eq!((with_nan[2], with_nan[3]), (0.0, 3.0));
    assert_eq!(sample_range(&[f32::NAN]), (0.0, 0.0));
}

/// The time a 45 MP frame of three channels takes to warp by a
/// similarity, bilinear and Lanczos-3, on the threads rayon has.
/// Ignored: a timing, not a check. `RAYON_NUM_THREADS=4 cargo test
/// --release -p greycard-core -- --ignored --nocapture
/// a_45_mp_warp`.
#[test]
#[ignore]
fn a_45_mp_warp() {
    let (w, h) = (8256usize, 5504usize);
    let src: Vec<f32> = (0..w * h * 3)
        .map(|i| ((i * 7919) % 1000) as f32 / 1000.0)
        .collect();
    let t = Transform::similarity(1.002, 0.5f64.to_radians(), middle(w, h), [2.0, -1.5]);
    for kernel in [
        Kernel::Bilinear,
        Kernel::Lanczos3,
        Kernel::Bilinear,
        Kernel::Lanczos3,
    ] {
        let start = std::time::Instant::now();
        let out = warp_samples(&src, w, h, 3, &t, Edge::Fill(f32::NAN), kernel);
        println!(
            "{w}x{h}x3 {}: {:.2} s ({} threads)",
            kernel.name(),
            start.elapsed().as_secs_f64(),
            rayon::current_num_threads()
        );
        drop(out);
    }
}

/// A plane convolved with `taps` (offset, offset, weight), the
/// taps clamped at the border.
fn convolved(src: &[f32], width: usize, height: usize, taps: &[(isize, isize, f32)]) -> Vec<f32> {
    (0..width * height)
        .into_par_iter()
        .map(|k| {
            let (x, y) = ((k % width) as isize, (k / width) as isize);
            taps.iter()
                .map(|&(dx, dy, v)| {
                    let xx = (x + dx).clamp(0, width as isize - 1) as usize;
                    let yy = (y + dy).clamp(0, height as isize - 1) as usize;
                    v * src[yy * width + xx]
                })
                .sum()
        })
        .collect()
}

fn gaussian(sigma: f64) -> Vec<(isize, isize, f32)> {
    let r = (3.0 * sigma).ceil() as isize;
    let mut taps = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = (dx * dx + dy * dy) as f64;
            taps.push((dx, dy, (-d2 / (2.0 * sigma * sigma)).exp() as f32));
        }
    }
    normalized(taps)
}

/// A lens's out-of-focus disc: its transfer function goes negative
/// past the first zero.
fn disc(radius: f64) -> Vec<(isize, isize, f32)> {
    let r = radius.ceil() as isize;
    let mut taps = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if (dx as f64).hypot(dy as f64) <= radius {
                taps.push((dx, dy, 1.0));
            }
        }
    }
    normalized(taps)
}

/// A cat's eye, the disc cut by the lens's rim off axis: not
/// symmetric, so its transfer function has a phase. Moved so that
/// its centroid is on the pixel, as a blur that does not shift the
/// picture.
fn cats_eye(radius: f64, cut: f64) -> Vec<(isize, isize, f32)> {
    let r = radius.ceil() as isize + 1;
    let mut points = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let (x, y) = (dx as f64, dy as f64);
            if x.hypot(y) <= radius && (x - cut * radius).hypot(y) <= radius {
                points.push((x, y));
            }
        }
    }
    let cx = points.iter().map(|p| p.0).sum::<f64>() / points.len() as f64;
    let mut taps = std::collections::BTreeMap::<(isize, isize), f32>::new();
    for (x, y) in points {
        let x = x - cx;
        let (x0, f) = (x.floor(), (x - x.floor()) as f32);
        *taps.entry((x0 as isize, y as isize)).or_default() += 1.0 - f;
        *taps.entry((x0 as isize + 1, y as isize)).or_default() += f;
    }
    normalized(taps.into_iter().map(|((x, y), v)| (x, y, v)).collect())
}

fn normalized(taps: Vec<(isize, isize, f32)>) -> Vec<(isize, isize, f32)> {
    let sum: f32 = taps.iter().map(|t| t.2).sum();
    taps.into_iter().map(|(x, y, v)| (x, y, v / sum)).collect()
}

/// A defocus that grows away from a column, as a scene's depth runs
/// across a frame: the Gaussians of 0 to 8 pixels blended by `x`,
/// the deviation `steep` times the distance from `focus` (a share
/// of the width).
fn ramped(src: &[f32], width: usize, height: usize, focus: f64, steep: f64) -> Vec<f32> {
    let sigmas = [0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0];
    let levels: Vec<Vec<f32>> = sigmas
        .iter()
        .map(|&s| {
            if s == 0.0 {
                src.to_vec()
            } else {
                convolved(src, width, height, &gaussian(s))
            }
        })
        .collect();
    (0..width * height)
        .map(|k| {
            let x = (k % width) as f64 / width as f64;
            let s = (steep * (x - focus).abs()).min(8.0);
            let i = sigmas.iter().rposition(|&v| v <= s).unwrap_or(0);
            let j = (i + 1).min(sigmas.len() - 1);
            let t = if j > i {
                ((s - sigmas[i]) / (sigmas[j] - sigmas[i])) as f32
            } else {
                0.0
            };
            levels[i][k] * (1.0 - t) + levels[j][k] * t
        })
        .collect()
}

/// Two frames of one picture under different blurs, the second
/// moved by `truth`: the reference blurred as `a`, the moving frame
/// as `b` and then taken through the truth's inverse, so the fit
/// should come back with the truth.
fn blurred_pair(
    width: usize,
    height: usize,
    a: impl Fn(&[f32]) -> Vec<f32>,
    b: impl Fn(&[f32]) -> Vec<f32>,
    truth: &Transform,
) -> (Vec<f32>, Vec<f32>) {
    let sharp = reference(width, height);
    let moving = warp_plane(
        &b(&sharp),
        width,
        height,
        width,
        height,
        &truth.inverse().expect("a truth"),
        Edge::Clamp,
        Kernel::Cubic,
    );
    (a(&sharp), moving)
}

fn similarity_options(refine: Refine) -> Options {
    Options {
        model: Model::Similarity,
        refine,
        ..Default::default()
    }
}

/// The known-answer construction: one picture under two different
/// blurs, a Gaussian, a lens's disc, an off-axis cat's eye, and a
/// defocus ramping across the frame, the second frame moved by a
/// known similarity. The gradient fit alone reads a third to three
/// fifths of a pixel of the blurs' difference as motion at the
/// corners (0.59 under the Gaussian, 0.54 the disc, 0.39 the cat's
/// eye, 0.35 the ramps); the refinement leaves 0.04, 0.02, 0.01, and
/// 0.16. A ramp steep enough to change the blur by a pixel across a
/// patch is past what the phase is blind to, and the guard turns
/// such a pair away more often than not.
#[test]
fn the_phase_refinement_is_blind_to_a_difference_in_blur() {
    let (width, height) = (480usize, 320);
    let truth = Transform::similarity(
        1.004,
        0.08f64.to_radians(),
        middle(width, height),
        [2.3, -1.6],
    );
    let same = |p: &[f32]| p.to_vec();
    type Blur<'a> = Box<dyn Fn(&[f32]) -> Vec<f32> + 'a>;
    let cases: Vec<(&str, Blur, Blur, f64)> = vec![
        (
            "a Gaussian of 3",
            Box::new(same),
            Box::new(|p| convolved(p, width, height, &gaussian(3.0))),
            0.15,
        ),
        (
            "a disc of 4",
            Box::new(same),
            Box::new(|p| convolved(p, width, height, &disc(4.0))),
            0.15,
        ),
        (
            "a cat's eye of 4",
            Box::new(same),
            Box::new(|p| convolved(p, width, height, &cats_eye(4.0, 0.6))),
            0.15,
        ),
        (
            "ramps of defocus across the frame",
            Box::new(|p| ramped(p, width, height, 0.35, 8.0)),
            Box::new(|p| ramped(p, width, height, 0.65, 8.0)),
            0.25,
        ),
    ];
    for (name, a, b, most) in cases {
        let (reference, moving) = blurred_pair(width, height, a, b, &truth);
        let off = |refine| {
            let fit = fit(
                &reference,
                &moving,
                width,
                height,
                &similarity_options(refine),
            )
            .expect("a fit");
            error(&fit, &truth, width, height)
        };
        let (gradient, phase) = (off(Refine::None), off(Refine::Phase));
        println!("{name}: the gradient fit {gradient:.3} px off, refined {phase:.3}");
        assert!(phase < most, "{name}: refined {phase:.3} px off");
        assert!(
            gradient > most,
            "{name}: the gradient fit {gradient:.3} px off"
        );
    }
}

/// A pure shift, no blur, from the identity: found to a few
/// hundredths of a pixel.
#[test]
fn the_phase_refinement_finds_a_known_shift() {
    let (width, height) = (480usize, 320);
    let truth = Transform::translation(1.7, -0.9);
    let moving = moved(width, height, &truth);
    let phased = refine_by_phase(
        &reference(width, height),
        &moving,
        width,
        height,
        Model::Similarity,
        &Transform::IDENTITY,
    )
    .expect("refined");
    let off = phased.transform.corner_distance(&truth, width, height);
    println!("{phased:?}: {off:.4} px off");
    assert!(off < 0.05, "{off} px off");
    assert!(phased.agreement.miss < 0.05, "{}", phased.agreement.miss);
}

/// A frame with nothing in it: no patch has a phase to read.
#[test]
fn a_featureless_frame_is_not_refined() {
    let (width, height) = (480usize, 320);
    let flat = vec![0.4f32; width * height];
    let got = refine_by_phase(
        &flat,
        &flat,
        width,
        height,
        Model::Similarity,
        &Transform::IDENTITY,
    );
    assert_eq!(got, Err(Unrefined::Patches));
}

/// Started further off than a patch can read, a fifth of its side
/// and more, the refinement does not hand back a wrong answer: it
/// finds the truth or it says it did not settle or did not agree.
#[test]
fn a_start_past_the_patches_reach_is_not_refined_wrongly() {
    let (width, height) = (480usize, 320);
    let truth = Transform::IDENTITY;
    let sharp = reference(width, height);
    for off in [8.0, 14.0, 20.0, 40.0] {
        let got = refine_by_phase(
            &sharp,
            &sharp,
            width,
            height,
            Model::Similarity,
            &Transform::translation(off, 0.0),
        );
        println!("started {off} px off: {got:?}");
        if let Ok(phased) = got {
            let left = phased.transform.corner_distance(&truth, width, height);
            assert!(left < 0.05, "started {off} px off, ended {left:.3} px off");
        }
    }
}

/// A repeating pattern: a grating of 24-pixel period over the
/// texture's faint copy, moved by a fraction of the period. Started
/// within a patch's reach, the refinement finds it. A start a whole
/// period off is the same picture to every patch, and only the
/// gradient fit's reach, which the refinement starts from, can tell
/// it apart; the refinement keeps whichever period it was handed.
#[test]
fn a_repeating_pattern_is_refined_within_its_reach() {
    let (width, height) = (480usize, 320);
    let pattern = |x: f64, y: f64| {
        let period = 24.0;
        let w = 2.0 * std::f64::consts::PI / period;
        (0.5 + 0.3 * (w * x).sin() * (w * y).sin()) as f32 + 0.1 * texture(x, y)
    };
    let truth = Transform::translation(3.1, 1.2);
    let back = truth.inverse().expect("invertible");
    let a = plane_of(width, height, pattern);
    let b = plane_of(width, height, |x, y| {
        let (u, v) = back.apply(x, y);
        pattern(u, v)
    });
    let phased = refine_by_phase(
        &a,
        &b,
        width,
        height,
        Model::Similarity,
        &Transform::translation(1.0, 0.0),
    )
    .expect("refined");
    let off = phased.transform.corner_distance(&truth, width, height);
    assert!(off < 0.1, "{off} px off");
}

/// One strong patch, on a moving leaf or a sunlit edge, holding most
/// of the weight and moving its own way, against two hundred weaker
/// ones that agree with each other: the fit leans to the strong patch,
/// the weighted median miss is about its own, 0.32, and alone would
/// let the refinement through. The patch count (1.2 patches' worth)
/// and the plain median (3.2) see it.
#[test]
fn one_strong_patch_cannot_pass_the_guard_alone() {
    let (w, h) = (960usize, 640usize);
    let mut field: Vec<Shift> = Vec::new();
    for j in 0..10 {
        for i in 0..20 {
            let (x, y) = (24.0 + 48.0 * i as f64, 32.0 + 64.0 * j as f64);
            // A few hundredths of a pixel of reading noise.
            let wobble = 0.03 * ((i * 7 + j * 13) % 5) as f64 - 0.06;
            field.push((x, y, 0.3 + wobble, -0.2 - wobble, 1.0));
        }
    }
    field.push((480.0, 320.0, 3.0, 2.0, 2000.0));
    let (_, agreement) = transform_of_shifts(&field, Model::Similarity, w, h).expect("a transform");
    // The weighted median alone would keep it.
    assert!(agreement.miss < PHASE_MISS_MOST, "{agreement:?}");
    assert!(
        refused(&agreement, PHASE_MISS_MOST).is_some(),
        "{agreement:?} kept"
    );
    // And the same field without the strong patch is kept.
    field.pop();
    let (_, agreement) = transform_of_shifts(&field, Model::Similarity, w, h).expect("a transform");
    assert_eq!(refused(&agreement, PHASE_MISS_MOST), None, "{agreement:?}");
}
