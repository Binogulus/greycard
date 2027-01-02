use super::*;
use greycard_core::image::WorkingImage;

use super::super::file::{Origin, write};
use super::super::format::Format;
use super::super::rendering::{Pixels, render};
use super::super::settings::Settings;
use super::super::tests::{embedded, scratch};
use crate::finish;

#[test]
fn the_profiles_say_what_the_matrices_do() {
    // A working-space color through the matrix into the space,
    // encoded, then through the profile back to XYZ, lands where
    // the same color through the sRGB matrix and profile does.
    use lcms2::{Intent, PixelFormat, Profile, Transform};
    let to_xyz = |space: Space, rgb: [f32; 3]| -> [f64; 3] {
        let profile = Profile::new_icc(&space.icc().unwrap()).unwrap();
        let xyz = Profile::new_xyz();
        let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
            &profile,
            PixelFormat::RGB_FLT,
            &xyz,
            PixelFormat::XYZ_DBL,
            Intent::RelativeColorimetric,
        )
        .unwrap();
        let m = space.matrix();
        let lin = [0, 1, 2].map(|r| m[r][0] * rgb[0] + m[r][1] * rgb[1] + m[r][2] * rgb[2]);
        let enc = lin.map(|v| space.recode(finish::encode(v.clamp(0.0, 1.0))));
        let mut out = [[0f64; 3]];
        t.transform_pixels(&[enc], &mut out);
        out[0]
    };
    // A color inside all three gamuts.
    let color = [0.4, 0.3, 0.2];
    let reference = to_xyz(Space::Srgb, color);
    for space in [
        Space::DisplayP3,
        Space::Rec2020,
        Space::AdobeRgb,
        Space::ProPhotoRgb,
    ] {
        let xyz = to_xyz(space, color);
        for k in 0..3 {
            assert!(
                (xyz[k] - reference[k]).abs() < 2e-3,
                "{}: {xyz:?} vs {reference:?}",
                space.name()
            );
        }
    }
    // Rec.2020 is the working space: its matrix is the identity.
    let m = Space::Rec2020.matrix();
    for r in 0..3 {
        for c in 0..3 {
            let want = if r == c { 1.0 } else { 0.0 };
            assert!((m[r][c] - want).abs() < 1e-5, "{m:?}");
        }
    }
}

#[test]
fn the_five_names_round_trip() {
    let names = [
        "sRGB",
        "Display P3",
        "Rec.2020",
        "Adobe RGB",
        "ProPhoto RGB",
    ];
    assert_eq!(Space::ALL.map(Space::name), names);
    for name in names {
        assert_eq!(Space::from_name(name).map(Space::name), Some(name));
    }
    assert_eq!(Space::from_name("Adobe"), None);
    assert_eq!(Space::from_name("ProPhoto"), None);
}

#[test]
fn the_spaces_under_the_srgb_curve_encode_as_they_did() {
    // `recode` leaves the finish's value alone, bit for bit, and a
    // render writes what the finish quantizes, as it did before
    // there was a curve to choose.
    for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
        for i in 0..=65535u32 {
            let v = i as f32 / 65535.0;
            assert_eq!(space.recode(v).to_bits(), v.to_bits(), "{}", space.name());
        }
    }
    let (w, h) = (24, 16);
    let data: Vec<f32> = (0..w * h * 3)
        .map(|i| ((i * 37) % 101) as f32 / 90.0)
        .collect();
    let image = WorkingImage {
        width: w,
        height: h,
        data,
    };
    let edit = greycard_edit::Edit::default();
    let source = (w as u32, h as u32);
    for space in [Space::Srgb, Space::DisplayP3, Space::Rec2020] {
        for format in [Format::Jpeg, Format::Tiff] {
            let settings = Settings {
                format,
                space: space.into(),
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
            let global = finish::Baked::global(&edit, finish::Source::SCENE);
            let m = space.matrix();
            let plain = |q: &(dyn Fn(f32) -> u32 + Sync)| -> Vec<u32> {
                finish::finish_with(
                    &image,
                    None,
                    &global,
                    &[],
                    |x, y| (x as f32 / w as f32, y as f32 / w as f32),
                    |_, _| (0.0, None),
                    None,
                    None,
                    None,
                    &m,
                    q,
                )
            };
            match &rendered.pixels {
                // A JPEG at the default quality, under the dither's.
                Pixels::Eight(p) => {
                    let want = plain(&|v| (v * 255.0).round() as u32);
                    assert!(p.iter().zip(&want).all(|(a, b)| *a as u32 == *b));
                }
                Pixels::Sixteen(p) => {
                    let want = plain(&|v| (v * 65535.0).round() as u32);
                    assert!(p.iter().zip(&want).all(|(a, b)| *a as u32 == *b));
                }
            }
        }
    }
}

#[test]
fn the_gamma_spaces_encode_with_their_gamma_and_their_profiles_say_so() {
    // The profile read back by lcms: a grey's luminance is the
    // value to the 563/256 (Adobe RGB) or the 461/256 (ProPhoto
    // RGB), and that is what a linear light recodes to, to within
    // 1/4096.
    use lcms2::{Intent, PixelFormat, Profile, Transform};
    for (space, gamma) in [
        (Space::AdobeRgb, ADOBE_RGB_GAMMA),
        (Space::ProPhotoRgb, PROPHOTO_GAMMA),
    ] {
        let profile = Profile::new_icc(&space.icc().unwrap()).unwrap();
        let xyz = Profile::new_xyz();
        let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
            &profile,
            PixelFormat::RGB_FLT,
            &xyz,
            PixelFormat::XYZ_DBL,
            Intent::RelativeColorimetric,
        )
        .unwrap();
        let mut worst = 0f64;
        for lin in [0.0f32, 0.001, 0.01, 0.05, 0.18, 0.35, 0.6, 0.9, 1.0] {
            let e = space.recode(finish::encode(lin));
            let mut out = [[0f64; 3]];
            t.transform_pixels(&[[e; 3]], &mut out);
            let off = (out[0][1] - lin as f64).abs();
            worst = worst.max(off);
            assert!(off < 1.0 / 4096.0, "{space:?} {lin}: {out:?}");
            // And the curve itself.
            let want = (lin as f64).powf(1.0 / gamma);
            assert!(
                (e as f64 - want).abs() < 1e-6,
                "{space:?} {lin}: {e} vs {want}"
            );
        }
        eprintln!("{space:?} profile round trip, worst luminance error {worst:e}");
        // The finish's own view of the space is the sRGB curve.
        let view = Profile::new_icc(&space.finish_icc().unwrap()).unwrap();
        let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
            &view,
            PixelFormat::RGB_FLT,
            &xyz,
            PixelFormat::XYZ_DBL,
            Intent::RelativeColorimetric,
        )
        .unwrap();
        let mut out = [[0f64; 3]];
        t.transform_pixels(&[[finish::encode(0.18); 3]], &mut out);
        assert!((out[0][1] - 0.18).abs() < 1.0 / 4096.0, "{space:?} {out:?}");
    }
}

/// With the switch off, a file in any space but sRGB still carries
/// its profile, in every format: without it every viewer reads the
/// values as sRGB's. An sRGB file goes without, but for a JPEG XL,
/// which names its color always ([`jxl_tests`]).
#[test]
fn only_an_srgb_file_goes_without_its_profile() {
    let (w, h) = (8usize, 6usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let dir = scratch("embed-off");
    for space in Space::ALL.into_iter().chain(Space::GREY) {
        for format in Format::ALL.into_iter().filter(|f| *f != Format::JpegXl) {
            let settings = Settings {
                format,
                space: space.into(),
                embed_profile: false,
                ..Settings::default()
            };
            let rendered = render(
                &image,
                &greycard_edit::Edit::default(),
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
            let path = dir.join(format!("off.{}", format.extension()));
            write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
            let wrote = settings.file_space();
            let icc = wrote.icc().unwrap();
            let what = format!("{} {}", space.name(), format.name());
            if wrote == Space::Srgb {
                assert!(!settings.embeds_profile(), "{what}");
                assert_eq!(embedded(&path, format, &icc), None, "{what}");
                assert!(settings.describe().contains("without its profile"));
            } else {
                assert!(settings.embeds_profile(), "{what}");
                assert_eq!(embedded(&path, format, &icc), Some(icc), "{what}");
                assert!(!settings.describe().contains("without its profile"));
            }
            // The stored switch is not rewritten.
            assert!(!settings.embed_profile);
        }
    }
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn an_adobe_rgb_jpeg_embeds_adobe_rgb() {
    use lcms2::{InfoType, Intent, Locale, PixelFormat, Profile, Transform};
    let (w, h) = (16, 12);
    let image = WorkingImage {
        width: w,
        height: h,
        data: vec![0.2; w * h * 3],
    };
    let settings = Settings {
        format: Format::Jpeg,
        space: Space::AdobeRgb.into(),
        ..Settings::default()
    };
    let rendered = render(
        &image,
        &greycard_edit::Edit::default(),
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
    let dir = std::env::temp_dir().join(format!("greycard-adobe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.jpg");
    write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
    let mut decoder = image::ImageReader::open(&path)
        .unwrap()
        .into_decoder()
        .unwrap();
    let icc = image::ImageDecoder::icc_profile(&mut decoder)
        .unwrap()
        .expect("a profile");
    assert_eq!(icc, Space::AdobeRgb.icc().unwrap());
    let profile = Profile::new_icc(&icc).unwrap();
    assert!(
        profile
            .info(InfoType::Description, Locale::none())
            .unwrap_or_default()
            .contains("Adobe RGB (compatible)")
    );
    // Its colorants, adapted to D50.
    let xyz = Profile::new_xyz();
    let t: Transform<[f32; 3], [f64; 3]> = Transform::new(
        &profile,
        PixelFormat::RGB_FLT,
        &xyz,
        PixelFormat::XYZ_DBL,
        Intent::RelativeColorimetric,
    )
    .unwrap();
    let mut out = [[0f64; 3]; 3];
    t.transform_pixels(
        &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        &mut out,
    );
    let want = [
        [0.6097, 0.3111, 0.0195],
        [0.2053, 0.6257, 0.0609],
        [0.1492, 0.0632, 0.7446],
    ];
    for (got, want) in out.iter().zip(want) {
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 1e-3, "{out:?}");
        }
    }
    crate::testing::remove_dir_retry(&dir);
}

/// The version 2 profile lcms reads as it read the version 4 one
/// it replaced: every color of a grid lands on the same XYZ.
#[test]
fn the_version_two_profile_transforms_as_version_four_did() {
    use lcms2::{Intent, PixelFormat, Profile, Transform};
    let xyz = Profile::new_xyz();
    let transform = |profile: &Profile| -> Transform<[f32; 3], [f64; 3]> {
        Transform::new(
            profile,
            PixelFormat::RGB_FLT,
            &xyz,
            PixelFormat::XYZ_DBL,
            Intent::RelativeColorimetric,
        )
        .unwrap()
    };
    let steps = 12;
    let grid: Vec<[f32; 3]> = (0..=steps)
        .flat_map(|r| (0..=steps).flat_map(move |g| (0..=steps).map(move |b| [r, g, b])))
        .map(|c| c.map(|v| v as f32 / steps as f32))
        .collect();
    for space in Space::ALL {
        let old = Profile::new_icc(&space.v4_profile(false).unwrap().icc().unwrap()).unwrap();
        let new = Profile::new_icc(&space.icc().unwrap()).unwrap();
        let mut a = vec![[0f64; 3]; grid.len()];
        let mut b = a.clone();
        transform(&old).transform_pixels(&grid, &mut a);
        transform(&new).transform_pixels(&grid, &mut b);
        let worst = a
            .iter()
            .zip(&b)
            .flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs()))
            .fold(0f64, f64::max);
        eprintln!("{}: worst XYZ difference {worst:e}", space.name());
        assert!(worst < 1e-3, "{}: {worst}", space.name());
    }
}

/// The shape Windows' photo viewer reads: version 2, `curv`
/// curves, `desc` and `text` names, the space's own white, and
/// nothing of version 4's.
#[test]
fn the_exported_profile_is_version_two() {
    for space in Space::ALL {
        let icc = space.icc().unwrap();
        let name = space.name();
        let u32_at = |at: usize| u32::from_be_bytes(icc[at..at + 4].try_into().unwrap());
        assert_eq!(u32_at(0) as usize, icc.len(), "{name}");
        assert_eq!(&icc[8..10], &[2, 0x10], "{name}: version 2.1");
        assert_eq!(&icc[12..16], b"mntr", "{name}");
        assert_eq!(&icc[36..40], b"acsp", "{name}");
        let tags: Vec<([u8; 4], &[u8])> = (0..u32_at(128) as usize)
            .map(|i| {
                let at = 132 + i * 12;
                let (offset, size) = (u32_at(at + 4) as usize, u32_at(at + 8) as usize);
                (
                    icc[at..at + 4].try_into().unwrap(),
                    &icc[offset..offset + size],
                )
            })
            .collect();
        let sigs: Vec<&[u8; 4]> = tags.iter().map(|(s, _)| s).collect();
        for want in [
            b"desc", b"cprt", b"wtpt", b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC",
        ] {
            assert!(sigs.contains(&want), "{name}: no {want:?}");
        }
        assert_eq!(tags.len(), 9, "{name}: {sigs:?}");
        let tag = |sig: &[u8; 4]| tags.iter().find(|(s, _)| s == sig).unwrap().1;
        assert_eq!(&tag(b"desc")[0..4], b"desc", "{name}");
        assert_eq!(&tag(b"cprt")[0..4], b"text", "{name}");
        let trc = tag(b"rTRC");
        assert_eq!(&trc[0..4], b"curv", "{name}");
        assert_eq!(tag(b"gTRC"), trc);
        assert_eq!(tag(b"bTRC"), trc);
        let entries = u32::from_be_bytes(trc[8..12].try_into().unwrap());
        match space.gamma() {
            Some(g) => {
                assert_eq!(entries, 1, "{name}");
                let held = u16::from_be_bytes([trc[12], trc[13]]);
                assert_eq!(f64::from(held), g * 256.0, "{name}");
            }
            None => assert_eq!(entries, 1024, "{name}"),
        }
        // The media white is the space's own: D65 but for
        // ProPhoto's D50, the connection space's.
        let white = if space == Space::ProPhotoRgb {
            [0.9642, 1.0, 0.8249]
        } else {
            [0.9505, 1.0, 1.089]
        };
        let wtpt = tag(b"wtpt");
        assert_eq!(&wtpt[0..4], b"XYZ ", "{name}");
        let xyz = [8, 12, 16]
            .map(|at| i32::from_be_bytes(wtpt[at..at + 4].try_into().unwrap()) as f64 / 65536.0);
        for (got, want) in xyz.iter().zip(white) {
            assert!((got - want).abs() < 1e-3, "{name}: {xyz:?}");
        }
        for v4 in [b"mluc", b"para", b"chad", b"chrm"] {
            assert!(!icc.windows(4).any(|w| w == v4), "{name}: {v4:?}");
        }
    }
}

/// Our own reader takes our own files: a picture under the
/// version 2 profile reads back as it did under the version 4 one,
/// through the single gamma and through the table.
#[test]
fn our_reader_reads_the_version_two_profile_as_version_four() {
    use image::ImageEncoder;
    use image::codecs::png::PngEncoder;
    let (w, h) = (64u32, 4u32);
    let samples: Vec<u16> = (0..w * h * 3)
        .map(|i| ((i * 2521) % 65536) as u16)
        .collect();
    let read = |icc: Vec<u8>| {
        let mut png = Vec::new();
        let mut enc = PngEncoder::new(&mut png);
        enc.set_icc_profile(icc).unwrap();
        let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_be_bytes()).collect();
        enc.write_image(&bytes, w, h, image::ExtendedColorType::Rgb16)
            .unwrap();
        greycard_core::picture::decode_picture(&png).unwrap()
    };
    for space in Space::ALL {
        let new = read(space.icc().unwrap());
        let old = read(space.v4_profile(false).unwrap().icc().unwrap());
        assert_eq!(new.space, old.space);
        let worst = new
            .image
            .data
            .iter()
            .zip(&old.image.data)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        eprintln!("{}: worst reader difference {worst:e}", space.name());
        assert!(worst < 1e-4, "{}: {worst}", space.name());
    }
}

/// lcms writes the second of its making into a profile's header,
/// so a profile built per export differed from one built a moment
/// later whenever the clock ticked between them; the metadata test
/// below failed that way on a slow runner, comparing the file's
/// profile with a fresh one.
#[test]
fn a_spaces_profile_is_the_same_bytes_every_time() {
    for space in Space::ALL {
        let first = space.icc().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(first, space.icc().unwrap(), "{}", space.name());
    }
}
