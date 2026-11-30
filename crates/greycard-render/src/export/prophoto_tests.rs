//! ProPhoto RGB (ROMM RGB, ISO 22028-2): the first output whose white
//! is not the working space's, against published values, and its
//! files read back through their profile in every format.

use super::grey_tests::scratch;
use super::*;
use lcms2::{Intent, PixelFormat, Profile, Transform};

/// ROMM RGB to XYZ under D50, as ISO 22028-2 gives it, to four places.
const ROMM_TO_XYZ: [[f64; 3]; 3] = [
    [0.7977, 0.1352, 0.0313],
    [0.2880, 0.7119, 0.0001],
    [0.0000, 0.0000, 0.8249],
];

/// Bradford's adaptation from D65 to D50, as Lindbloom publishes it.
const BRADFORD_D65_TO_D50: [[f64; 3]; 3] = [
    [1.0478112, 0.0228866, -0.0501270],
    [0.0295424, 0.9904844, -0.0170491],
    [-0.0092345, 0.0150436, 0.7521316],
];

/// Linear sRGB to linear ProPhoto through Bradford, rows: each column
/// an sRGB primary in ProPhoto, as Lindbloom's tables give them.
const SRGB_TO_PROPHOTO: [[f64; 3]; 3] = [
    [0.5293, 0.3300, 0.1407],
    [0.0984, 0.8734, 0.0282],
    [0.0169, 0.1177, 0.8654],
];

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn near(got: [[f64; 3]; 3], want: [[f64; 3]; 3], within: f64, what: &str) {
    for r in 0..3 {
        for c in 0..3 {
            assert!(
                (got[r][c] - want[r][c]).abs() < within,
                "{what}: {got:?} against {want:?}"
            );
        }
    }
}

/// The curve is ProPhoto's 1.8 as the common profile holds it, in
/// 256ths, and the profile says so: a wrong gamma in both the encode
/// and the profile would agree with itself and pass the rest.
#[test]
fn the_gamma_is_461_256ths() {
    assert_eq!(PROPHOTO_GAMMA * 256.0, 461.0);
    assert_eq!(Space::ProPhotoRgb.gamma(), Some(PROPHOTO_GAMMA));
    let icc = Space::ProPhotoRgb.icc().unwrap();
    // The one curve the three channels share: `curv`, one entry.
    let at = icc.windows(4).position(|w| w == b"curv").expect("a curve");
    assert_eq!(
        u32::from_be_bytes(icc[at + 8..at + 12].try_into().unwrap()),
        1
    );
    assert_eq!(u16::from_be_bytes([icc[at + 12], icc[at + 13]]), 461);
}

/// A profile to XYZ (D50), relative colorimetric.
fn to_pcs(icc: &[u8]) -> Transform<[f32; 3], [f64; 3]> {
    let profile = Profile::new_icc(icc).unwrap();
    Transform::new(
        &profile,
        PixelFormat::RGB_FLT,
        &Profile::new_xyz(),
        PixelFormat::XYZ_DBL,
        Intent::RelativeColorimetric,
    )
    .unwrap()
}

/// CIE L*a*b* of an XYZ under the connection space's D50.
fn lab(xyz: [f64; 3]) -> [f64; 3] {
    let f = |t: f64| {
        if t > (6.0f64 / 29.0).powi(3) {
            t.cbrt()
        } else {
            t / (3.0 * (6.0f64 / 29.0).powi(2)) + 4.0 / 29.0
        }
    };
    let [x, y, z] = [xyz[0] / 0.9642, xyz[1], xyz[2] / 0.8249].map(f);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// The primaries and the white are ROMM's: the space's own matrix,
/// and the embedded profile's colorants as lcms reads them back.
#[test]
fn the_primaries_and_white_are_romms() {
    let own = RgbSpace::PROPHOTO.to_xyz_matrix().unwrap().rows;
    near(own, ROMM_TO_XYZ, 4e-4, "the space's matrix");
    let icc = Space::ProPhotoRgb.icc().unwrap();
    let mut out = [[0f64; 3]; 4];
    to_pcs(&icc).transform_pixels(
        &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0; 3]],
        &mut out,
    );
    let columns = [0, 1, 2].map(|r| [0, 1, 2].map(|c| out[c][r]));
    near(columns, ROMM_TO_XYZ, 4e-4, "the profile's colorants");
    // White is D50, the connection space's, with nothing adapted.
    for (got, want) in out[3].iter().zip([0.9642, 1.0, 0.8249]) {
        assert!((got - want).abs() < 2e-4, "white {:?}", out[3]);
    }
    let profile = Profile::new_icc(&icc).unwrap();
    match profile.read_tag(lcms2::TagSignature::MediaWhitePointTag) {
        // To the s15Fixed16 the tag holds.
        lcms2::Tag::CIEXYZ(w) => {
            for (got, want) in [w.X, w.Y, w.Z].iter().zip([0.9642, 1.0, 0.8249]) {
                assert!((got - want).abs() < 1.0 / 65536.0, "{w:?}");
            }
        }
        _ => panic!("no white"),
    }
    assert!(
        profile
            .info(lcms2::InfoType::Description, lcms2::Locale::none())
            .unwrap_or_default()
            .contains("ProPhoto RGB (compatible)")
    );
}

/// The working space, D65, reaches ProPhoto, D50, through Bradford:
/// the output's matrix is ROMM's from XYZ after Lindbloom's published
/// adaptation after Rec.2020's to XYZ, and the working white is
/// ProPhoto's.
#[test]
fn the_output_matrix_adapts_d65_to_d50_by_bradford() {
    let to_xyz = WORKING_SPACE.to_xyz_matrix().unwrap().rows;
    let from_xyz = RgbSpace::PROPHOTO.from_xyz_matrix().unwrap().rows;
    let want = mul(from_xyz, mul(BRADFORD_D65_TO_D50, to_xyz));
    let got = Space::ProPhotoRgb.matrix().map(|r| r.map(f64::from));
    near(got, want, 3e-4, "the output matrix");
    for row in got {
        let white: f64 = row.iter().sum();
        assert!((white - 1.0).abs() < 1e-5, "{got:?}");
    }
}

/// sRGB's primaries land where the published tables put them in
/// ProPhoto, and a few patches inside sRGB, encoded as a ProPhoto file
/// holds them and read back through its profile, are the light the
/// same patches are as an sRGB file through sRGB's.
#[test]
fn srgb_patches_round_trip_through_the_file() {
    let from_srgb = RgbSpace::SRGB
        .to_space_matrix(&WORKING_SPACE, CAT)
        .unwrap()
        .rows;
    let to_prophoto = Space::ProPhotoRgb.matrix().map(|r| r.map(f64::from));
    near(
        mul(to_prophoto, from_srgb),
        SRGB_TO_PROPHOTO,
        3e-4,
        "sRGB to ProPhoto",
    );
    let lab_of = |space: Space, srgb: [f32; 3]| -> [f64; 3] {
        let from = from_srgb.map(|r| r.map(|v| v as f32));
        let c = apply3(&from, srgb);
        let lin = apply3(&space.matrix(), c);
        let enc = lin.map(|v| space.recode(finish::encode(v.clamp(0.0, 1.0))));
        let mut out = [[0f64; 3]];
        to_pcs(&space.icc().unwrap()).transform_pixels(&[enc], &mut out);
        lab(out[0])
    };
    // Linear sRGB: a mid grey, a skin, a sky, a foliage, and the three
    // primaries a little inside their corners.
    let patches = [
        [0.18f32, 0.18, 0.18],
        [0.40, 0.22, 0.15],
        [0.12, 0.20, 0.42],
        [0.10, 0.15, 0.05],
        [0.95, 0.01, 0.01],
        [0.01, 0.95, 0.01],
        [0.01, 0.01, 0.95],
    ];
    let mut worst = 0f64;
    for p in patches {
        let (a, b) = (lab_of(Space::ProPhotoRgb, p), lab_of(Space::Srgb, p));
        let de = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        worst = worst.max(de);
        assert!(de < 0.1, "{p:?}: {a:?} against {b:?}, ΔE {de}");
    }
    eprintln!("ProPhoto against sRGB through their profiles, worst ΔE {worst:e}");
}

fn apply3(m: &[[f32; 3]; 3], c: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * c[0] + m[r][1] * c[1] + m[r][2] * c[2])
}

/// Every format embeds the ProPhoto profile, and our own reader takes
/// each file back to the colors the sRGB file of the same picture
/// holds: within the 16-bit TIFF's rounding, and within the 8-bit
/// files' coarser steps (ProPhoto's wide gamut spreads 256 levels over
/// more color, which is why a ProPhoto export wants 16 bits).
#[test]
fn every_format_embeds_prophoto_and_reads_back() {
    let (w, h) = (128usize, 32usize);
    // Ramps of colors well inside sRGB, where its gamut op leaves them,
    // in the working space.
    let from_srgb = RgbSpace::SRGB
        .to_space_matrix(&WORKING_SPACE, CAT)
        .unwrap()
        .rows
        .map(|r| r.map(|v| v as f32));
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let t = (i % w) as f32 / (w - 1) as f32;
        let srgb = [[0.05 + 0.4 * t, 0.12, 0.08], [0.1, 0.06 + 0.25 * t, 0.2]][(i / w) % 2];
        *px = apply3(&from_srgb, srgb);
    }
    let edit = greycard_edit::Edit::default();
    let dir = scratch("prophoto-files");
    let read = |space: Space, format: Format| {
        let settings = Settings {
            format,
            space: space.into(),
            quality: 100,
            ..Settings::default()
        };
        let rendered = render(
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
        let path = dir.join(format!("{}.{}", space.name(), format.extension()));
        write(&rendered, &settings, &path, None, &Origin::default()).unwrap();
        let want = space.icc().unwrap();
        if matches!(format, Format::Tiff | Format::Tiff8) {
            // The TIFF's profile is its tag's bytes as they are.
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.windows(want.len()).any(|b| b == want), "{space:?}");
        } else {
            let mut decoder = image::ImageReader::open(&path)
                .unwrap()
                .into_decoder()
                .unwrap();
            let icc = image::ImageDecoder::icc_profile(&mut decoder).unwrap();
            assert_eq!(icc, Some(want), "{space:?} {format:?}");
        }
        greycard_core::picture::decode_picture_path(&path).unwrap()
    };
    for (format, within) in [
        (Format::Tiff, 2e-4),
        (Format::Png, 8e-3),
        (Format::Tiff8, 8e-3),
        (Format::WebP, 8e-3),
        (Format::Jpeg, 2.5e-2),
    ] {
        let wide = read(Space::ProPhotoRgb, format);
        let srgb = read(Space::Srgb, format);
        assert_eq!(wide.space, "ProPhoto RGB (compatible)", "{format:?}");
        let worst = wide
            .image
            .data
            .iter()
            .zip(&srgb.image.data)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        eprintln!("{format:?}: ProPhoto read back against sRGB, worst {worst:e}");
        assert!(worst < within, "{format:?}: {worst}");
    }
    crate::testing::remove_dir_retry(&dir);
}
