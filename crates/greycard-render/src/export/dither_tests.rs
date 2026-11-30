//! The 8-bit exports' dither: a slow ramp without bands in PNG, WebP,
//! and a high-quality JPEG, never more than a level off, black and
//! white kept solid, the same every time, and a JPEG under the
//! threshold and sixteen bits only rounded.

use super::*;
use image::ImageEncoder;

/// A ramp of one stop over `w` pixels, dark under the default edit
/// (about levels 8 to 18 in sRGB), in `color`.
fn ramp(w: usize, h: usize, color: [f32; 3]) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let v = 0.004 * 2f32.powf((i % w) as f32 / (w - 1) as f32);
        *px = color.map(|c| c * v);
    }
    image
}

fn rendered_with(image: &WorkingImage, settings: &Settings) -> Rendered {
    render(
        image,
        &greycard_edit::Edit::default(),
        &greycard_edit::NoStores,
        (image.width as u32, image.height as u32),
        settings,
        &Default::default(),
        1.0,
        None,
        finish::Source::SCENE,
        None,
        None,
    )
}

fn rendered(image: &WorkingImage, format: Format, space: Space) -> Rendered {
    rendered_with(
        image,
        &Settings {
            format,
            space: space.into(),
            quality: 100,
            ..Settings::default()
        },
    )
}

fn eight(r: Rendered) -> Vec<u8> {
    match r.pixels {
        Pixels::Eight(p) => p,
        Pixels::Sixteen(_) => panic!("eight bits asked for"),
    }
}

/// `pixels`, three channels, through the JPEG encoder the export
/// writes with at `quality`, and decoded.
fn through_jpeg(pixels: &[u8], w: usize, h: usize, quality: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality)
        .write_image(pixels, w as u32, h as u32, image::ExtendedColorType::Rgb8)
        .unwrap();
    image::load_from_memory(&bytes)
        .unwrap()
        .to_rgb8()
        .into_raw()
}

#[test]
fn a_dithered_sample_is_within_a_level_and_black_and_white_stay_exact() {
    for i in 0..=4096u32 {
        let v = i as f32 / 4096.0;
        let round = (v * 255.0).round() as i32;
        for (x, y, c) in [(0, 0, 0), (17, 3, 1), (4095, 9000, 2), (123_456, 7, 0)] {
            let d = dithered(v, x, y, c);
            assert!((i32::from(d) - round).abs() <= 1, "{v} at {x},{y},{c}: {d}");
            assert_eq!(d, dithered(v, x, y, c), "the same every time");
        }
    }
    for y in 0..64 {
        for x in 0..64 {
            for c in 0..3 {
                assert_eq!(dithered(0.0, x, y, c), 0);
                assert_eq!(dithered(1.0, x, y, c), 255);
                assert_eq!(dithered(-0.1, x, y, c), 0);
                assert_eq!(dithered(1.1, x, y, c), 255);
            }
        }
    }
}

/// A flat field's mean, over 256 by 256 pixels and three channels,
/// and whether every sample was the one value.
fn field(level: f32) -> (f32, Option<u8>) {
    let v = level / 255.0;
    let (mut sum, mut first, mut solid) = (0u64, None, true);
    for y in 0..256 {
        for x in 0..256 {
            for c in 0..3 {
                let d = dithered(v, x, y, c);
                sum += u64::from(d);
                solid &= *first.get_or_insert(d) == d;
            }
        }
    }
    (sum as f32 / (256.0 * 256.0 * 3.0), first.filter(|_| solid))
}

#[test]
fn a_flat_field_between_two_levels_keeps_its_mean() {
    // A quarter of the way from level 40 to 41: the field's mean is
    // there, not at 40 where rounding puts every pixel, and each
    // channel draws its own dither.
    let (mean, solid) = field(40.25);
    assert!((mean - 40.25).abs() < 0.01, "{mean}");
    assert_eq!(solid, None);
    let v = 40.25 / 255.0;
    let neutral = (0..256 * 256)
        .filter(|i| {
            let d = [0, 1, 2].map(|c| dithered(v, i % 256, i / 256, c));
            d[0] == d[1] && d[1] == d[2]
        })
        .count();
    assert!(neutral < 256 * 256 * 3 / 4, "{neutral} pixels neutral");
}

/// Near black and white the dither narrows: a field within half a
/// level of an end is that end, solid, and one within a level is no
/// further from its value on average than rounding put it; nothing is
/// clamped, so nothing is pulled in. A blown light the rail holds a
/// hair under white stays white.
#[test]
fn a_field_near_black_or_white_stays_solid_and_keeps_its_mean() {
    for level in [0.001f32, 0.3, 0.49, 254.51, 254.7, 254.97, 254.999] {
        let (mean, solid) = field(level);
        let end = if level < 128.0 { 0 } else { 255 };
        assert_eq!(solid, Some(end), "{level}: {mean}");
    }
    for level in [0.6f32, 0.8, 1.5, 253.5, 254.2, 254.4] {
        let (mean, _) = field(level);
        let rounding = (level.round() - level).abs();
        assert!(
            (mean - level).abs() <= rounding + 0.01,
            "{level}: {mean}, rounding {rounding}"
        );
    }
    // A level or more from the ends, the full dither: the mean is the
    // value's.
    for level in [1.0f32, 1.3, 128.6, 253.7, 254.0] {
        let (mean, _) = field(level);
        assert!((mean - level).abs() < 0.01, "{level}: {mean}");
    }
}

/// The bands of a slow ramp: each column's mean over the rows, a
/// 32-pixel box of those, against the sixteen-bit export's, RMS in
/// 8-bit levels. Rounding alone leaves a saw a level high (0.26);
/// the dither, its grain averaged away.
fn bands(eight: &[u8], sixteen: &[u16], w: usize, h: usize, channels: usize, c: usize) -> f32 {
    let column = |f: &dyn Fn(usize) -> f32| -> Vec<f32> {
        (0..w)
            .map(|x| (0..h).map(|y| f((y * w + x) * channels + c)).sum::<f32>() / h as f32)
            .collect()
    };
    let ours = column(&|i| f32::from(eight[i]));
    let want = column(&|i| f32::from(sixteen[i]) / 257.0);
    let k = 32;
    let (mut s2, mut n) = (0.0f32, 0);
    for x in k / 2..w - k / 2 {
        let a: f32 = ours[x - k / 2..x + k / 2].iter().sum();
        let b: f32 = want[x - k / 2..x + k / 2].iter().sum();
        s2 += ((a - b) / k as f32).powi(2);
        n += 1;
    }
    (s2 / n as f32).sqrt()
}

#[test]
fn a_slow_dark_ramp_exports_without_bands() {
    let (w, h) = (1024, 48);
    for (what, color) in [("grey", [1.0, 1.0, 1.0]), ("red", [1.0, 0.25, 0.4])] {
        let image = ramp(w, h, color);
        for space in [
            Space::Srgb,
            Space::Rec2020,
            Space::AdobeRgb,
            Space::GreyGamma22,
        ] {
            let channels = if space.is_grey() { 1 } else { 3 };
            let Pixels::Sixteen(sixteen) = rendered(&image, Format::Tiff, space).pixels else {
                panic!("a TIFF is sixteen bits");
            };
            for format in [Format::Png, Format::WebP] {
                // A grey WebP is on the sRGB curve, not the TIFF's.
                if space.is_grey() && format == Format::WebP {
                    continue;
                }
                let p = eight(rendered(&image, format, space));
                for c in 0..channels {
                    // A channel within a level of black is rounded
                    // more than dithered (red's green, about level 1).
                    let lowest = (0..w)
                        .map(|x| f32::from(sixteen[x * channels + c]) / 257.0)
                        .fold(f32::MAX, f32::min);
                    if lowest < 1.5 {
                        continue;
                    }
                    let b = bands(&p, &sixteen, w, h, channels, c);
                    assert!(
                        b < 0.06,
                        "{what} {} {} channel {c}: {b}",
                        space.name(),
                        format.name()
                    );
                }
                // The same export twice is the same pixels.
                assert!(p == eight(rendered(&image, format, space)), "{what}");
            }
            // A JPEG at the threshold, as the file is read back: its
            // grain mostly survives the encoder, and the bands are
            // well under those of the same JPEG rounded.
            if channels == 3 {
                let at = |dither| Settings {
                    format: Format::Jpeg,
                    space: space.into(),
                    quality: DITHER_JPEG_QUALITY,
                    dither,
                    ..Settings::default()
                };
                let ours = through_jpeg(
                    &eight(rendered_with(&image, &at(true))),
                    w,
                    h,
                    DITHER_JPEG_QUALITY,
                );
                let rounded = through_jpeg(
                    &eight(rendered_with(&image, &at(false))),
                    w,
                    h,
                    DITHER_JPEG_QUALITY,
                );
                // The ramp's own channel: red's or grey's green.
                let c = if what == "red" { 0 } else { 1 };
                let (b, r) = (
                    bands(&ours, &sixteen, w, h, 3, c),
                    bands(&rounded, &sixteen, w, h, 3, c),
                );
                assert!(b < 0.9 * r, "{what} {} JPEG: {b} against {r}", space.name());
            }
        }
    }
}

/// A JPEG under the threshold is rounded: the pixels are the
/// undithered ones to the byte, as every 8-bit export was before the
/// dither.
#[test]
fn a_jpeg_under_the_threshold_is_rounded() {
    let (w, h) = (256, 8);
    let image = ramp(w, h, [1.0, 0.25, 0.4]);
    for quality in [75, 92, DITHER_JPEG_QUALITY - 1] {
        let at = |dither| Settings {
            format: Format::Jpeg,
            quality,
            dither,
            ..Settings::default()
        };
        assert!(
            eight(rendered_with(&image, &at(true))) == eight(rendered_with(&image, &at(false))),
            "quality {quality}"
        );
    }
    let at = |dither| Settings {
        format: Format::Jpeg,
        quality: DITHER_JPEG_QUALITY,
        dither,
        ..Settings::default()
    };
    assert!(eight(rendered_with(&image, &at(true))) != eight(rendered_with(&image, &at(false))));
}

/// Without the dither eight bits are rounded: every row of a ramp
/// across is its first row, as with the dither none is.
#[test]
fn settings_without_the_dither_round() {
    let (w, h) = (256, 8);
    let image = ramp(w, h, [1.0, 0.25, 0.4]);
    for dither in [false, true] {
        let p = eight(rendered_with(
            &image,
            &Settings {
                format: Format::Png,
                dither,
                ..Settings::default()
            },
        ));
        let row = w * 3;
        let same = (1..h).all(|y| p[y * row..(y + 1) * row] == p[..row]);
        assert_eq!(same, !dither, "dither {dither}");
    }
}

/// A guard more than a check of the change: sixteen bits were only
/// ever rounded, and this passes without the dither too.
#[test]
fn a_sixteen_bit_export_is_rounded_not_dithered() {
    let (w, h) = (256, 8);
    let image = ramp(w, h, [1.0, 0.25, 0.4]);
    for space in [Space::Srgb, Space::GreyGamma22] {
        let Pixels::Sixteen(sixteen) = rendered(&image, Format::Tiff, space).pixels else {
            panic!("a TIFF is sixteen bits");
        };
        let channels = if space.is_grey() { 1 } else { 3 };
        // Every row of a ramp across is the first row, bit for bit.
        let row = w * channels;
        for y in 1..h {
            assert_eq!(
                sixteen[y * row..(y + 1) * row],
                sixteen[..row],
                "{}",
                space.name()
            );
        }
    }
}
