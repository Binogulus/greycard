use super::super::space::{ADOBE_RGB_GAMMA, PROPHOTO_GAMMA, Space};
use super::super::tests::scratch;
use super::*;

/// A synthetic camera profile with a tone curve, a look table fitted
/// under per channel, and a general one, by name.
struct Curved;

fn table(comment: &str) -> greycard_core::lut::Look {
    // A 2-node table that swaps red and blue: plainly visible.
    let cube =
        format!("{comment}LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n");
    let lut = greycard_core::lut::Lut3d::from_cube(&cube).unwrap();
    greycard_core::lut::Look::new(std::sync::Arc::new(lut), 1.0).unwrap()
}

impl greycard_edit::Loader for Curved {
    fn profile(&self, _: &str) -> Option<std::sync::Arc<greycard_core::color::Profile>> {
        let bytes = greycard_core::testing::dcp::synthetic();
        let dcp = greycard_core::dcp::Dcp::from_bytes(&bytes).unwrap();
        Some(std::sync::Arc::new(dcp.profile().unwrap()))
    }
    fn look(
        &self,
        name: &str,
        _: f32,
        _: greycard_edit::DisplayCurve,
    ) -> Option<greycard_core::lut::Look> {
        Some(match name {
            "Fitted" => table("# display_curve: channels\n"),
            _ => table(""),
        })
    }
}

/// Under the profile's own tone curve a look of ours is skipped and
/// a general one still applies; off, the fitted one is back. The
/// stored choice is never touched.
#[test]
fn a_fitted_look_is_skipped_under_the_profiles_curve_and_back_after() {
    use greycard_edit::camera::{Camera, ProfileChoice};
    use greycard_edit::look::{LookLut, LutChoice};
    let (w, h) = (6, 4);
    let mut image = WorkingImage::new(w, h);
    for (i, v) in image.data.iter_mut().enumerate() {
        *v = 0.02 + (i % 7) as f32 * 0.04 + (i % 3) as f32 * 0.03;
    }
    let render_with = |curve: bool, look: Option<&str>| -> Vec<u16> {
        let edit = greycard_edit::Edit {
            camera: Camera {
                profile: ProfileChoice::Named("P".into()),
                look_table: true,
                tone_curve: curve,
            },
            look_lut: LookLut {
                enabled: true,
                lut: look.map_or(LutChoice::None, |n| LutChoice::Named(n.into())),
                strength: 1.0,
            },
            ..Default::default()
        };
        let settings = Settings {
            format: Format::Tiff,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &Curved,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        match rendered.pixels {
            Pixels::Sixteen(p) => p,
            Pixels::Eight(p) => p.into_iter().map(u16::from).collect(),
        }
    };
    let bare_on = render_with(true, None);
    assert_ne!(bare_on, render_with(false, None), "the curve renders");
    assert_eq!(
        render_with(true, Some("Fitted")),
        bare_on,
        "fitted: skipped"
    );
    assert_ne!(render_with(true, Some("Film")), bare_on, "general: laid on");
    assert_ne!(
        render_with(false, Some("Fitted")),
        render_with(false, None),
        "switch off: the fitted look is back"
    );
}

#[test]
fn a_border_keeps_its_grey_on_every_curve() {
    use crate::border::{Border, Color};
    let (w, h) = (8usize, 6usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.3; w * h * 3],
    };
    let edit = greycard_edit::Edit::default();
    let render_with = |space: Space, color: Color| {
        let settings = Settings {
            format: Format::Tiff,
            space: space.into(),
            border: Some(Border { width: 0.25, color }),
            ..Settings::default()
        };
        let mut rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let plain = match &rendered.pixels {
            Pixels::Sixteen(p) => p.clone(),
            _ => unreachable!(),
        };
        border(&mut rendered, &settings);
        (rendered, plain, settings)
    };
    // The old spaces: the border is what `apply` makes of the
    // picture, with no recode.
    for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
        for color in Color::ALL {
            let (rendered, plain, settings) = render_with(space, color);
            let want = settings.border.unwrap().apply(&plain, w as u32, h as u32);
            let Pixels::Sixteen(p) = &rendered.pixels else {
                unreachable!()
            };
            assert_eq!(p, &want.0, "{} {}", space.name(), color.name());
        }
    }
    // Adobe RGB and ProPhoto RGB: the grey is the same light, so
    // the same L*.
    for (space, gamma) in [
        (Space::AdobeRgb, ADOBE_RGB_GAMMA),
        (Space::ProPhotoRgb, PROPHOTO_GAMMA),
    ] {
        for (color, level) in [(Color::LightGrey, 0.8f32), (Color::DarkGrey, 0.2)] {
            let (rendered, _, _) = render_with(space, color);
            let Pixels::Sixteen(p) = &rendered.pixels else {
                unreachable!()
            };
            let v = p[0] as f64 / 65535.0;
            let light = v.powf(gamma);
            let want = finish::decode(level) as f64;
            assert!(
                (light - want).abs() < 1e-3,
                "{space:?} {level}: {light} vs {want}"
            );
        }
    }
}

/// A mask with every section of a look moved, over a feathered
/// linear shape, the picture's planes and guide made from it: the
/// export, sixteen bits, at an opacity.
fn opacity_render(
    image: &WorkingImage,
    look: &greycard_edit::Look,
    opacity: f32,
    enabled: bool,
) -> Vec<u16> {
    use greycard_edit::mask::{Component, Mask, Shape};
    let mut edit = greycard_edit::Edit::default();
    edit.adjustments.push(greycard_edit::Adjustment {
        id: 1,
        enabled,
        mask: Mask {
            components: vec![Component {
                shape: Shape::Linear {
                    from: [0.2, 0.0],
                    to: [0.6, 0.0],
                    curvature: 0.0,
                },
                ..Component::default()
            }],
            invert: true,
            ..Default::default()
        },
        look: look.clone(),
        opacity,
        ..Default::default()
    });
    let (w, h) = (image.width, image.height);
    let wants = greycard_edit::DetailWants {
        texture: true,
        clarity: true,
        haze: true,
        structure: true,
        sharpen: false,
        sample: false,
    };
    let planes = crate::detail::DetailPlanes::make(image, None, 1.0, wants).unwrap();
    let bands = planes.to_image();
    let guide = finish::guide_plane(image);
    let shift = crate::testing::white_shift();
    let settings = Settings {
        format: Format::Tiff,
        ..Settings::default()
    };
    let rendered = render(
        image,
        &edit,
        &greycard_edit::NoStores,
        (w as u32, h as u32),
        &settings,
        &Default::default(),
        1.0,
        Some(&guide),
        finish::Source::SCENE,
        Some(&shift),
        Some((&bands, &planes.meta)),
    );
    let Pixels::Sixteen(p) = rendered.pixels else {
        panic!("a TIFF is sixteen bits")
    };
    p
}

/// A colored ramp with some texture, for the opacity checks.
fn opacity_frame() -> WorkingImage {
    let (w, h) = (96usize, 48usize);
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let v = 0.02 + 0.5 * x as f32 / w as f32;
            let t = if (x / 3 + y / 3) % 2 == 0 { 1.1 } else { 0.9 };
            let c = y as f32 / h as f32;
            data.extend_from_slice(&[v * t * (0.6 + c), v * t, v * t * (1.4 - c)]);
        }
    }
    WorkingImage {
        width: w,
        height: h,
        data,
    }
}

/// A mask's Opacity scales the weight its look goes on by, after
/// the invert and the feather: at none the export is the mask
/// switched off, to the bit, with every section of the look moved
/// (Light, white balance, curves and grading, mixer, color, tint,
/// Detail); at a share it is between, further from the picture
/// without it the more there is; and on exposure alone each pixel
/// moves one way as it rises.
#[test]
fn a_masks_opacity_scales_its_look() {
    use greycard_edit::grading::Wheel;
    let image = opacity_frame();
    let mut look = greycard_edit::Look::default();
    look.light.exposure = 0.8;
    look.light.tone.contrast = 1.3;
    look.light.tone.highlights = -0.5;
    look.light.tone.midtones = 0.4;
    look.light.tone.shadows = 0.6;
    look.light.tone.whites = 0.3;
    look.light.tone.blacks = -0.1;
    look.white_balance = greycard_edit::LocalWhite::Relative {
        mired: -40.0,
        tint: 0.004,
    };
    look.curves.parametric.lights = 0.3;
    look.grading.enabled = true;
    look.grading.shadows = Wheel {
        hue: 220.0,
        saturation: 0.5,
    };
    look.mixer.enabled = true;
    look.mixer.saturation[3] = 0.5;
    look.mixer.luminance[0] = -0.4;
    look.color.enabled = true;
    look.color.saturation = 0.4;
    look.color.vibrance = -0.3;
    look.tint.hue = 40.0;
    look.tint.amount = 0.3;
    look.detail = greycard_edit::Detail {
        enabled: true,
        texture: 0.6,
        clarity: 0.5,
        structure: -0.4,
        dehaze: 0.4,
        sharpen: 0.0,
        output_sharpen: 0.0,
        output_sharpen_radius: None,
        output_sharpen_threshold: None,
    };
    let off = opacity_render(&image, &look, 1.0, false);
    assert_eq!(opacity_render(&image, &look, 0.0, true), off, "none is off");
    let mean = |a: &[u16]| {
        a.iter()
            .zip(&off)
            .map(|(a, b)| (f64::from(*a) - f64::from(*b)).abs())
            .sum::<f64>()
            / a.len() as f64
    };
    let shares: Vec<f64> = [0.25, 0.5, 0.75, 1.0]
        .iter()
        .map(|&o| mean(&opacity_render(&image, &look, o, true)))
        .collect();
    assert!(shares[0] > 0.0, "{shares:?}");
    assert!(shares.windows(2).all(|p| p[0] < p[1]), "{shares:?}");
    // Exposure alone: every channel of every pixel walks one way.
    let mut lift = greycard_edit::Look::default();
    lift.light.exposure = 1.0;
    let steps: Vec<Vec<u16>> = [0.0, 0.3, 0.5, 0.8, 1.0]
        .iter()
        .map(|&o| opacity_render(&image, &lift, o, true))
        .collect();
    for p in steps.windows(2) {
        assert!(p[0].iter().zip(&p[1]).all(|(a, b)| a <= b));
    }
    assert!(steps[0] != steps[2] && steps[2] != steps[4]);
}

/// With the Detail section on, a range mask reads the picture from
/// before it, handed beside the planes: a Dehaze that moves a ramp's
/// lightness across a window's edges moves nothing of the window,
/// at the picture's size and through a resize.
#[test]
fn the_range_masks_read_the_picture_from_before_the_detail_section() {
    use greycard_edit::mask::{Component, Mask, Shape};
    let (w, h) = (192usize, 96usize);
    // A grey ramp under a bluish haze, a little darker lower down.
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let v = (0.03 + 0.6 * x as f32 / w as f32) * (1.0 - 0.2 * y as f32 / h as f32);
            data.extend_from_slice(&[v + 0.08, v + 0.09, v + 0.12]);
        }
    }
    let before = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let mut after = before.clone();
    greycard_core::develop::dehaze::dehaze(
        &mut after,
        &greycard_core::develop::dehaze::DehazeOptions::new(0.6),
    );
    let (low, high) = (0.55, 0.75);
    let mut edit = greycard_edit::Edit::default();
    edit.detail.dehaze = 0.6;
    let mut adjustment = greycard_edit::Adjustment {
        id: 1,
        mask: Mask {
            components: vec![Component {
                shape: Shape::Luminance {
                    low,
                    high,
                    low_feather: 0.0,
                    high_feather: 0.0,
                },
                ..Component::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    adjustment.look.light.exposure = -8.0;
    edit.adjustments.push(adjustment);
    assert!(edit.samples_before_detail());
    // Which pixels the window takes in, read off a picture.
    let window = |img: &WorkingImage| -> Vec<bool> {
        img.data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&px| {
                let l = finish::sample(px, None, 0.0).lightness;
                (low..=high).contains(&l)
            })
            .collect()
    };
    let moved = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let (in_before, in_after) = (window(&before), window(&after));
    assert!(
        moved(&in_before, &in_after) > w * h / 20,
        "the dehaze moves the window: {}",
        moved(&in_before, &in_after)
    );
    let planes = crate::detail::DetailPlanes::with_sample(
        None,
        Some(std::sync::Arc::new(before.clone())),
        1.0,
    )
    .unwrap();
    assert!(!planes.has_bands() && planes.wants.sample);
    let bands = planes.to_image();
    for long_edge in [None, Some(96)] {
        let settings = Settings {
            format: Format::Png,
            long_edge,
            ..Settings::default()
        };
        let rendered = render(
            &after,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            Some((&bands, &planes.meta)),
        );
        let Pixels::Eight(p) = &rendered.pixels else {
            panic!("a PNG here is eight bits")
        };
        let dark: Vec<bool> = p
            .as_chunks::<3>()
            .0
            .iter()
            .map(|px| px.iter().all(|&v| v < 12))
            .collect();
        let fitted = |img: &WorkingImage| fit(img, long_edge).unwrap_or_else(|| img.clone());
        let (b, a) = (window(&fitted(&before)), window(&fitted(&after)));
        assert_eq!(dark.len(), b.len());
        assert!(b.iter().any(|&v| v) && b.iter().any(|&v| !v));
        assert_eq!(
            moved(&dark, &b),
            0,
            "at {long_edge:?}: the window before the dehaze"
        );
        assert!(moved(&dark, &a) > dark.len() / 20, "at {long_edge:?}");
    }
    // Refined, against the picture from before the dehaze, as the
    // develop makes it then: the same pixels within a little, and
    // against the one after, the dehaze's.
    let settings = Settings {
        format: Format::Png,
        long_edge: None,
        ..Settings::default()
    };
    let coverage = |edit: &greycard_edit::Edit, picture: Option<&WorkingImage>| {
        let guide = picture.map(|p| {
            finish::guide_plane(&after)
                .with_picture(Some(std::sync::Arc::new(crate::refine::mask_picture(p))))
        });
        let rendered = render(
            &after,
            edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            1.0,
            guide.as_ref(),
            finish::Source::SCENE,
            None,
            Some((&bands, &planes.meta)),
        );
        let Pixels::Eight(p) = &rendered.pixels else {
            panic!("a PNG here is eight bits")
        };
        p.as_chunks::<3>()
            .0
            .iter()
            .map(|px| px.iter().all(|&v| v < 12))
            .collect::<Vec<bool>>()
    };
    let unrefined = coverage(&edit, None);
    let mut refined = edit.clone();
    refined.adjustments[0].mask.refine = 0.05;
    let (before_detail, after_detail) = (
        coverage(&refined, Some(&before)),
        coverage(&refined, Some(&after)),
    );
    let share = |a: &[bool]| moved(a, &unrefined) as f32 / unrefined.len() as f32;
    eprintln!(
        "refined against unrefined, pixels apart: on the picture before the dehaze {:.4}, \
         after it {:.4}",
        share(&before_detail),
        share(&after_detail)
    );
    assert!(share(&before_detail) < 0.01);
    assert!(share(&after_detail) > 0.05);
}

#[test]
fn a_watermark_moves_its_box_and_nothing_else() {
    let (w, h) = (900usize, 600usize);
    // A gradient, so "unchanged" is a real comparison.
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[x as f32 / w as f32, y as f32 / h as f32, 0.2]);
        }
    }
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let dir = scratch("watermark-export");
    let png = crate::watermark::tests::bar_png(&dir, 30);
    let edit = greycard_edit::Edit::default();
    let plain = Settings {
        format: Format::Png,
        long_edge: Some(600),
        ..Settings::default()
    };
    let render_with = |settings: &Settings| {
        let mut r = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        mark(&mut r, settings).unwrap();
        let Pixels::Eight(p) = r.pixels else {
            panic!("a PNG is eight bits")
        };
        (r.width, r.height, p)
    };
    let (pw, ph, base) = render_with(&plain);
    assert_eq!((pw, ph), (600, 400));
    use crate::watermark::{Kind, Mark, Position};
    let marks = [
        Mark {
            kind: Kind::Image { path: png },
            position: Position::TopLeft,
            size: 0.2,
            margin: 0.05,
            opacity: 0.5,
        },
        Mark {
            kind: Kind::Text {
                text: "greycard".into(),
                white: true,
            },
            position: Position::BottomRight,
            size: 0.3,
            margin: 0.05,
            opacity: 0.5,
        },
    ];
    // The boxes: 120 x 60 at 30, 30; and 180 wide, its right and
    // bottom 30 in.
    let boxes = [
        (30u32, 30u32, 150u32, 90u32),
        (600 - 30 - 181, 250, 571, 371),
    ];
    for (m, b) in marks.into_iter().zip(boxes) {
        let settings = Settings {
            watermark: Some(m),
            ..plain.clone()
        };
        let (_, _, marked) = render_with(&settings);
        let mut moved = 0;
        for y in 0..ph {
            for x in 0..pw {
                let i = ((y * pw + x) * 3) as usize;
                let inside = x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
                if marked[i..i + 3] != base[i..i + 3] {
                    assert!(inside, "moved at {x},{y} outside {b:?}");
                    moved += 1;
                }
            }
        }
        assert!(moved > 500, "{moved}");
    }
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_border_goes_round_the_resized_picture_and_the_mark_over_both() {
    use crate::border::{Border, Color};
    let (w, h) = (900usize, 600usize);
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&[x as f32 / w as f32, y as f32 / h as f32, 0.2]);
        }
    }
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let edit = greycard_edit::Edit::default();
    let finished = |settings: &Settings| {
        let mut r = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        border(&mut r, settings);
        mark(&mut r, settings).unwrap();
        r
    };
    let plain = Settings {
        format: Format::Tiff,
        long_edge: Some(600),
        ..Settings::default()
    };
    let framed = Settings {
        border: Some(Border {
            width: 0.05,
            color: Color::LightGrey,
        }),
        ..plain.clone()
    };
    let a = finished(&plain);
    let b = finished(&framed);
    // 5 % of the resized long edge, 600: 30 px a side.
    assert_eq!((a.width, a.height), (600, 400));
    assert_eq!((b.width, b.height), (660, 460));
    let (Pixels::Sixteen(pa), Pixels::Sixteen(pb)) = (&a.pixels, &b.pixels) else {
        panic!("a TIFF is sixteen bits")
    };
    for y in 0..460u32 {
        for x in 0..660u32 {
            let i = ((y * 660 + x) * 3) as usize;
            if (30..630).contains(&x) && (30..430).contains(&y) {
                let j = (((y - 30) * 600 + x - 30) * 3) as usize;
                assert_eq!(pb[i..i + 3], pa[j..j + 3], "({x}, {y})");
            } else {
                assert_eq!(pb[i..i + 3], [52428; 3], "({x}, {y})");
            }
        }
    }
    assert!(framed.describe().contains("a light grey border 5 %"));

    // A mark at the bottom right sits its margin in from the file's
    // edges, border and all: a share of the file's long edge.
    let dir = scratch("border-mark");
    let marked = Settings {
        watermark: Some(crate::watermark::Mark {
            kind: crate::watermark::Kind::Image {
                path: crate::watermark::tests::bar_png(&dir, 30),
            },
            position: crate::watermark::Position::BottomRight,
            size: 0.1,
            margin: 0.01,
            opacity: 1.0,
        }),
        ..framed.clone()
    };
    let m = finished(&marked);
    assert_eq!((m.width, m.height), (660, 460));
    let Pixels::Sixteen(pm) = &m.pixels else {
        panic!("a TIFF is sixteen bits")
    };
    // The mark is 66 by 33 with its right and bottom 7 px in, so
    // the middle of its bar lies in the band: white over grey.
    let i = (((460 - 7 - 16) * 660 + 660 - 7 - 33) * 3) as usize;
    assert_eq!(pm[i..i + 3], [65535; 3]);
    crate::testing::remove_dir_retry(&dir);
}
