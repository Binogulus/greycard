use super::super::file::{Origin, write};
use super::super::format::Format;
use super::super::rendering::{Pixels, render};
use super::super::settings::{Enlarge, Settings, Sharpen};
use super::super::space::Space;
use super::*;
use crate::finish;

/// A frame too large to hold is cut at twice the export's size, or
/// as near it as the limit allows, always larger than the export
/// and fitting to the very size the whole frame would; never for an
/// export at full size, or one as large as the frame, or one that
/// cannot be held itself.
#[test]
fn a_frame_too_large_is_cut_near_the_size_asked() {
    let limit = 200_000_000;
    let frame = (22_917, 15_311);
    let at = reduced_frame(frame, Some(2048), limit).unwrap();
    let fitted = fit_size(frame.0, frame.1, Some(2048)).unwrap();
    assert_eq!(at, (2 * fitted.0 as usize, 2 * fitted.1 as usize));
    for (edge, frame) in [
        (13_000, (22_917, 15_311)),
        (15_000, (15_311, 22_917)),
        (16_000, (24_001, 16_003)),
        (9_999, (17_001, 12_997)),
    ] {
        let at = reduced_frame(frame, Some(edge), limit).unwrap();
        assert!(at.0 * at.1 <= limit, "{at:?}");
        assert!(at.0.max(at.1) > edge as usize, "{at:?}");
        assert_eq!(
            fit_size(at.0, at.1, Some(edge)),
            fit_size(frame.0, frame.1, Some(edge)),
            "{frame:?} at {edge}"
        );
    }
    assert_eq!(reduced_frame(frame, None, limit), None);
    assert_eq!(reduced_frame(frame, Some(22_917), limit), None);
    assert_eq!(reduced_frame(frame, Some(20_000), limit), None);
}

/// Where the limit is tight and the short side narrow, the one
/// short side that rounds to the fit's beside the long side a
/// pixel either way of the room the limit leaves is not held with
/// it; a long side further down still finds a cut, the one of
/// the longest long side, held and fitting to the whole frame's
/// size.
#[test]
fn a_frame_too_large_is_cut_further_down_where_it_must_be() {
    for (frame, edge, limit, want) in [
        ((4388, 417), 2968, 884_014, (3048, 290)),
        ((164, 4013), 137, 1412, (8, 176)),
        ((3746, 267), 1414, 277_652, (1969, 141)),
        ((214_077, 12_961), 53_419, 200_000_000, (57_474, 3479)),
    ] {
        let at = reduced_frame(frame, Some(edge), limit);
        assert_eq!(at, Some(want), "{frame:?} at {edge}");
        assert!(want.0 * want.1 <= limit && want.0.max(want.1) > edge as usize);
        assert_eq!(
            fit_size(want.0, want.1, Some(edge)),
            fit_size(frame.0, frame.1, Some(edge))
        );
    }
}

/// An export made larger is the picture at that size: a mask and the
/// vignette stay on the same place of it, and a range mask reads the
/// enlarged picture. Made smaller again it is the export at the
/// picture's own size.
#[test]
fn an_enlarged_export_is_the_same_picture() {
    use greycard_edit::mask::{Component, Shape};
    let (w, h) = (96usize, 64usize);
    let mut image = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let k = (y * w + x) * 3;
            image.data[k] = 0.05 + 0.3 * x as f32 / w as f32;
            image.data[k + 1] = 0.05 + 0.3 * y as f32 / h as f32;
            image.data[k + 2] = 0.2;
        }
    }
    let mut edit = greycard_edit::Edit::default();
    edit.vignette.enabled = true;
    edit.vignette.amount = -0.6;
    let mut a = greycard_edit::Adjustment {
        id: 1,
        ..Default::default()
    };
    a.mask.components.push(Component {
        shape: Shape::Radial {
            center: [0.3, 0.2],
            radius: [0.2, 0.15],
            angle: 10.0,
            feather: 1.0,
        },
        ..Default::default()
    });
    a.look.light.exposure = 1.0;
    edit.adjustments.push(a);
    let radial_alone = edit.clone();
    let mut a = greycard_edit::Adjustment {
        id: 2,
        ..Default::default()
    };
    a.mask.components.push(Component {
        shape: Shape::Luminance {
            low: 0.5,
            high: 1.0,
            low_feather: 0.3,
            high_feather: 0.0,
        },
        ..Default::default()
    });
    a.look.light.exposure = 0.5;
    edit.adjustments.push(a);
    let made = |edit: &greycard_edit::Edit, enlarge| {
        let settings = Settings {
            format: Format::Tiff,
            enlarge,
            sharpen: Sharpen::Off,
            ..Settings::default()
        };
        let r = render(
            &image,
            edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            f32::INFINITY,
            None,
            finish::Source::Display,
            None,
            None,
        );
        let Pixels::Sixteen(p) = r.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        (r.width as usize, r.height as usize, p)
    };
    let (_, _, own) = made(&edit, Enlarge::Off);
    assert!(
        own != made(&radial_alone, Enlarge::Off).2,
        "the range mask acts"
    );
    let (lw, lh, large) = made(&edit, Enlarge::X200);
    assert_eq!((lw, lh), (2 * w, 2 * h));
    // The large picture's blocks of four against the picture's
    // pixels, and against the pixels one to the right, which is how
    // far off a misplaced one would be. Off the edges, where the
    // filter reads the border twice.
    let (mut off, mut beside) = (0.0f64, 0.0f64);
    for y in 4..h - 4 {
        for x in 4..w - 4 {
            for c in 0..3 {
                let at = |x: usize, y: usize| f32::from(large[(y * lw + x) * 3 + c]);
                let mean = (at(2 * x, 2 * y)
                    + at(2 * x + 1, 2 * y)
                    + at(2 * x, 2 * y + 1)
                    + at(2 * x + 1, 2 * y + 1))
                    / 4.0;
                let was = |x: usize| f32::from(own[(y * w + x) * 3 + c]);
                off += f64::from((mean - was(x)).abs());
                beside += f64::from((mean - was(x + 1)).abs());
            }
        }
    }
    assert!(off * 50.0 < beside, "{off} against {beside}");
}

#[test]
fn output_sharpening_steepens_the_edges_and_leaves_the_flats() {
    // A soft vertical edge in a mid grey, blurred over a few
    // pixels, with a flat field beside it; downsized to half.
    let (w, h) = (256, 128);
    let mut data = Vec::with_capacity(w * h * 3);
    for _y in 0..h {
        for x in 0..w {
            let t = ((x as f32 - 128.0) / 6.0).tanh() * 0.5 + 0.5;
            let v = 0.1 + 0.4 * t;
            data.extend_from_slice(&[v, v * 0.8, v * 0.6]);
        }
    }
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let edit = greycard_edit::Edit::default();
    let source = (w as u32, h as u32);
    let at = |level: Sharpen| {
        let settings = Settings {
            format: Format::Tiff,
            long_edge: Some(128),
            sharpen: level,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            source,
            &settings,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        assert_eq!((rendered.width, rendered.height), (128, 64));
        p
    };
    let (off, low, standard, high) = (
        at(Sharpen::Off),
        at(Sharpen::Low),
        at(Sharpen::Standard),
        at(Sharpen::High),
    );
    // The steepest step along the middle row, in the green.
    let slope = |p: &[u16]| {
        let row = &p[32 * 128 * 3..33 * 128 * 3];
        (0..127)
            .map(|x| (row[x * 3 + 1] as i32 - row[(x + 1) * 3 + 1] as i32).abs())
            .max()
            .unwrap()
    };
    // On this edge, half a dozen pixels wide before the resize,
    // the levels steepen it by about one, three and six percent;
    // the point spread deconvolved is the resize's, so a wide edge
    // moves little and the pixel-level detail of a photograph
    // moves most.
    assert!(slope(&low) > slope(&off));
    assert!(slope(&standard) > slope(&low));
    assert!(slope(&high) > slope(&standard));
    // Far from the edge nothing moves, and color ratios hold on
    // the edge itself.
    for p in [&low, &standard, &high] {
        for x in [4usize, 120] {
            let i = (32 * 128 + x) * 3;
            assert!(
                p[i].abs_diff(off[i]) <= 2,
                "flat at {x}: {} vs {}",
                p[i],
                off[i]
            );
        }
        let i = (32 * 128 + 64) * 3;
        let ratio = |p: &[u16]| p[i + 1] as f32 / p[i] as f32;
        assert!((ratio(p) - ratio(&off)).abs() < 0.01);
    }
}

#[test]
fn a_resize_keeps_the_light_and_a_tiff_keeps_the_bits() {
    let (w, h) = (64, 40);
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let v = ((x + y) % 7) as f32 * 0.05;
            data.extend_from_slice(&[v, v * 0.5, 0.1]);
        }
    }
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let mean = |img: &WorkingImage| img.data.iter().sum::<f32>() / img.data.len() as f32;
    let small = fit(&image, Some(32)).unwrap();
    assert_eq!((small.width, small.height), (32, 20));
    assert!((mean(&small) - mean(&image)).abs() < 2e-3);
    assert!(fit(&image, Some(64)).is_none(), "never enlarged");

    let edit = greycard_edit::Edit::default();
    let source = (image.width as u32, image.height as u32);
    let settings = Settings {
        format: Format::Tiff,
        long_edge: Some(32),
        space: Space::DisplayP3.into(),
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &edit,
        &greycard_edit::NoStores,
        source,
        &settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    );
    let Pixels::Sixteen(p) = &rendered.pixels else {
        panic!("a TIFF is sixteen bits")
    };
    assert_eq!(p.len(), 32 * 20 * 3);
    let dir = std::env::temp_dir().join(format!("greycard-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.tif");
    write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
    let back = image::open(&path).unwrap().into_rgb16();
    assert_eq!(back.as_raw(), p);
    // The JPEG carries the profile.
    let jpeg = Settings {
        format: Format::Jpeg,
        ..settings
    };
    let path = dir.join("t.jpg");
    write(
        &render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            source,
            &jpeg,
            &Default::default(),
            1.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        ),
        &jpeg,
        &path,
        None,
        &Origin::default(),
    )
    .unwrap();
    let mut decoder = image::ImageReader::open(&path)
        .unwrap()
        .into_decoder()
        .unwrap();
    let icc = image::ImageDecoder::icc_profile(&mut decoder)
        .unwrap()
        .expect("a profile");
    assert_eq!(icc, Space::DisplayP3.icc().unwrap());
    crate::testing::remove_dir_retry(&dir);
}

/// A smaller export keeps the light over one: a grey ramp to scene
/// 1.9, exported at full size and at half under exposure -1.5,
/// reads the same at each scene value, where the resize used to hold
/// everything over one at one and the half-size export went flat
/// past scene 1.0 (56856 from 1.14 to 1.80, against 58445 to 62871
/// at full size).
#[test]
fn a_smaller_export_keeps_the_light_over_one() {
    let (w, h) = (240usize, 60usize);
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        px.fill(1.9 * (i % w) as f32 / w as f32);
    }
    let mut edit = greycard_edit::Edit::default();
    edit.light.exposure = -1.5;
    let at = |long_edge| {
        let settings = Settings {
            format: Format::Tiff,
            sharpen: Sharpen::Off,
            long_edge,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            2.0,
            None,
            finish::Source::SCENE,
            None,
            None,
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        (rendered.width as usize, p)
    };
    let (fw, full) = at(None);
    let (hw, half) = at(Some(120));
    assert_eq!((fw, hw), (w, w / 2));
    let row = h / 4;
    let mut last = 0;
    for x in (70..115).step_by(5) {
        // Half-size pixel x covers full-size pixels 2x and 2x + 1.
        let small = half[(row / 2 * hw + x) * 3];
        let large = (u32::from(full[(row * fw + 2 * x) * 3])
            + u32::from(full[(row * fw + 2 * x + 1) * 3]))
            / 2;
        let scene = 1.9 * (2 * x + 1) as f32 / w as f32;
        assert!(small > last, "flat at scene {scene}: {small}");
        assert!(
            (i64::from(small) - i64::from(large)).abs() < 40,
            "scene {scene}: {small} at half, {large} at full"
        );
        last = small;
    }
}

/// The output sharpen's edge gain on a hard grey step, encoded 0.3
/// to 0.7: what the sharpen adds to the step's span from its darkest
/// to its lightest pixel near it, over the step, the same export with
/// the output sharpen off taken away, so the resize's own ring is
/// not counted. Sixteen bits, no sheet sharpening.
fn edge_gain(
    image: &WorkingImage,
    output: greycard_edit::OutputSharpen,
    long_edge: Option<u32>,
) -> f32 {
    let span = |output| {
        let edit = greycard_edit::Edit {
            output_sharpen: output,
            ..Default::default()
        };
        let settings = Settings {
            format: Format::Tiff,
            sharpen: Sharpen::Off,
            long_edge,
            ..Settings::default()
        };
        let (w, h) = (image.width as u32, image.height as u32);
        let rendered = render(
            image,
            &edit,
            &greycard_edit::NoStores,
            (w, h),
            &settings,
            &Default::default(),
            f32::INFINITY,
            None,
            finish::Source::Display,
            None,
            None,
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        let (rw, rh) = (rendered.width as usize, rendered.height as usize);
        // The middle row, twenty pixels of this picture either side
        // of the step, past the widest blur's reach and the ring's.
        let row = &p[(rh / 2) * rw * 3..(rh / 2 + 1) * rw * 3];
        let near = (rw / 2 - 20..rw / 2 + 20).map(|x| f32::from(row[x * 3]) / 65535.0);
        let (lo, hi) = near.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        hi - lo
    };
    let off = greycard_edit::OutputSharpen {
        amount: 0.0,
        ..output
    };
    (span(output) - span(off)) / 0.4
}

/// A hard grey step across the middle of a frame 6144 wide, 3
/// times 2048, so the step falls on a pixel's edge at 2048 too.
fn hard_step() -> WorkingImage {
    let (w, h) = (6144usize, 24usize);
    let mut image = WorkingImage::new(w, h);
    let (dark, light) = (finish::decode(0.3), finish::decode(0.7));
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        px.fill(if i % w < w / 2 { dark } else { light });
    }
    image
}

/// The radius is in the pixels of the picture made: an export at 2048
/// of a frame 6144 wide gives a grating as much gain at a frequency
/// of its own pixels as the full-size export of a frame 2048 wide
/// gives the same grating, within a fifth of a percent (1e-4
/// measured). The old radius, a third of a pixel there, gave radius
/// 3 a gain of 1.43 at a period of 6 against the full size's 2.00,
/// and radius 1 about none. A grating and not a step, because a
/// step's own edge is not the same at the two sizes: Lanczos spreads
/// a hard step over two of the smaller picture's pixels, and the
/// sharpen reads that softer edge (the hard step's added span,
/// printed: 0.21 at full size and 0.05 at 2048 at radius 0.5, 0.60
/// and 0.30 at 1, 0.87 and 0.68 at 3; before, at 2048, 0.00, 0.00,
/// and 0.30).
#[test]
fn the_same_radius_gives_the_same_edge_gain_at_any_size() {
    let image = hard_step();
    for radius in [0.5f32, 1.0, 2.0, 3.0] {
        let output = greycard_edit::OutputSharpen {
            amount: 1.0,
            radius,
            threshold: 0.0,
            ..Default::default()
        };
        let full = edge_gain(&image, output, None);
        let small = edge_gain(&image, output, Some(2048));
        eprintln!(
            "radius {radius}: a hard step's added span {full:.3} at full size, \
             {small:.3} at 2048"
        );
        assert!(small > 0.04, "radius {radius}: {small} at 2048");
        for period in [4.0f32, 6.0, 12.0] {
            let a = grating_gain(2048, period, output, None);
            let b = grating_gain(6144, 3.0 * period, output, Some(2048));
            eprintln!("  period {period}: gain {a:.4} full size, {b:.4} at 2048");
            assert!(a > 1.02, "radius {radius}, period {period}: {a}");
            assert!(
                (a - b).abs() < 2e-3 * a,
                "radius {radius}, period {period}: {a} full size, {b} at 2048"
            );
        }
    }
}

/// The output sharpen's gain on a grey grating `period` pixels of a
/// frame `w` wide, encoded 0.5 ± 0.15, exported at `long_edge`: the
/// grating's amplitude at its own frequency in the export, sharpened
/// over unsharpened, in the middle row's middle half.
fn grating_gain(
    w: usize,
    period: f32,
    output: greycard_edit::OutputSharpen,
    long_edge: Option<u32>,
) -> f32 {
    let h = 12usize;
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        let x = (i % w) as f32 + 0.5;
        let v = 0.5 + 0.15 * (std::f32::consts::TAU * x / period).sin();
        px.fill(finish::decode(v));
    }
    let amplitude = |output| {
        let edit = greycard_edit::Edit {
            output_sharpen: output,
            ..Default::default()
        };
        let settings = Settings {
            format: Format::Tiff,
            sharpen: Sharpen::Off,
            long_edge,
            ..Settings::default()
        };
        let rendered = render(
            &image,
            &edit,
            &greycard_edit::NoStores,
            (w as u32, h as u32),
            &settings,
            &Default::default(),
            f32::INFINITY,
            None,
            finish::Source::Display,
            None,
            None,
        );
        let Pixels::Sixteen(p) = rendered.pixels else {
            panic!("a TIFF is sixteen bits")
        };
        let (rw, rh) = (rendered.width as usize, rendered.height as usize);
        let out_period = period * rw as f32 / w as f32;
        let row = &p[(rh / 2) * rw * 3..(rh / 2 + 1) * rw * 3];
        let (mut re, mut im) = (0.0f64, 0.0f64);
        let (a, b) = (rw / 4, 3 * rw / 4);
        for x in a..b {
            let v = f64::from(row[x * 3]) / 65535.0;
            let t = std::f64::consts::TAU * (x as f64 + 0.5) / f64::from(out_period);
            re += v * t.cos();
            im += v * t.sin();
        }
        (2.0 * (re * re + im * im).sqrt() / (b - a) as f64) as f32
    };
    let off = greycard_edit::OutputSharpen {
        amount: 0.0,
        ..output
    };
    amplitude(output) / amplitude(off)
}
