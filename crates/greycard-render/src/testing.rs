//! Helpers the tests here share with the editor's own: a scratch
//! folder's removal, a camera profile for the masks' white balances,
//! a camera body by name and a watermark picture. Built for this
//! crate's tests and, behind the `testing` feature, for the editor's.

use std::path::PathBuf;

pub use greycard_core::testing::remove_dir_retry;

/// A camera profile with a warm and a daylight calibration, the
/// matrices of an ordinary sensor (a little wider than Rec.2020 in its
/// reds, a little narrower in its blues), for the masks' white
/// balances in tests that have no raw: the profile and a develop at
/// 5500 K, what [`greycard_edit::WhiteShift`] is made from.
pub fn white_shift() -> greycard_edit::WhiteShift {
    let frame = frame();
    let profile = greycard_core::color::profile_from_frame(&frame).expect("two calibrations");
    let base = greycard_core::color::white_balance_at(
        &profile,
        greycard_core::TempTint {
            cct: 5500.0,
            duv: 0.0,
        },
    )
    .expect("daylight resolves");
    greycard_edit::WhiteShift::new(profile, &base)
}

/// A two by two frame of an ordinary sensor with a warm and a daylight
/// calibration, and no DNG tags: [`white_shift`]'s.
pub fn frame() -> greycard_core::RawFrame {
    use greycard_core::raw::{
        Calibration, CfaPattern, LevelPattern, Levels, Samples, SensorLayout,
    };
    let calibration = |illuminant: u16, m: [f32; 9]| Calibration {
        illuminant,
        color_matrix: m.to_vec(),
        forward_matrix: None,
    };
    greycard_core::RawFrame {
        make: "Test".into(),
        model: "Cam".into(),
        other_names: Vec::new(),
        width: 2,
        height: 2,
        channels: 1,
        layout: SensorLayout::Cfa(CfaPattern::rggb()),
        samples: Samples::U16(vec![0; 4]),
        levels: Levels {
            black: LevelPattern::uniform(0.0, 1),
            white: LevelPattern::uniform(1.0, 1),
            black_deltas: None,
            saturation: None,
        },
        as_shot_coefficients: Some([2.0, 1.0, 1.6]),
        calibrations: vec![
            calibration(
                17,
                [
                    1.1564, -0.4626, -0.1081, -0.4229, 1.2260, 0.2187, -0.0711, 0.1500, 0.6268,
                ],
            ),
            calibration(
                21,
                [
                    0.9766, -0.2953, -0.1254, -0.4276, 1.2116, 0.2433, -0.0437, 0.1336, 0.5131,
                ],
            ),
        ],
        crop: None,
        orientation: Default::default(),
        shot: Default::default(),
        dng: Default::default(),
    }
}

/// A picture `size` high and twice as wide, clear but for a white
/// bar across its middle half, written as a PNG under `dir`.
pub fn bar_png(dir: &std::path::Path, size: u32) -> PathBuf {
    let mut img = image::RgbaImage::new(size * 2, size);
    for (_, y, p) in img.enumerate_pixels_mut() {
        let inside = y >= size / 4 && y < size * 3 / 4;
        p.0 = if inside {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 0]
        };
    }
    let path = dir.join("mark.png");
    img.save(&path).unwrap();
    path
}

/// The body the GFX 100S II's raws name, as the decoder reads them.
pub const GFX: (&str, &str) = ("FUJIFILM", "GFX100S II");

/// An RGB matrix ICC profile built here, as a file a user might load:
/// its white and primaries as chromaticities, a gamma a channel, and
/// its description. Wide: Wide Gamut RGB's primaries under D50. Narrow:
/// primaries inside sRGB's, under D65.
pub fn matrix_profile(wide: bool, words: &str) -> Vec<u8> {
    use lcms2::{CIExyY, CIExyYTRIPLE, Locale, MLU, Profile, Tag, TagSignature, ToneCurve};
    let point = |x: f64, y: f64| CIExyY { x, y, Y: 1.0 };
    let (white, primaries, gammas) = if wide {
        (
            point(0.3457, 0.3585),
            [(0.7347, 0.2653), (0.1152, 0.8264), (0.1566, 0.0177)],
            [2.2, 2.2, 2.2],
        )
    } else {
        (
            point(0.3127, 0.3290),
            [(0.58, 0.33), (0.32, 0.55), (0.17, 0.10)],
            [1.8, 2.0, 2.4],
        )
    };
    let [r, g, b] = primaries.map(|(x, y)| point(x, y));
    let curves = gammas.map(ToneCurve::new);
    let mut profile = Profile::new_rgb(
        &white,
        &CIExyYTRIPLE {
            Red: r,
            Green: g,
            Blue: b,
        },
        &[&curves[0], &curves[1], &curves[2]],
    )
    .expect("lcms builds the profile");
    let mut description = MLU::new(1);
    description.set_text_ascii(words, Locale::none());
    profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description));
    profile.icc().expect("lcms writes the profile")
}
