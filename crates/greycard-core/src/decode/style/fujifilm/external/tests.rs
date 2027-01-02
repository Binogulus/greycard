use super::super::{FUJI_DEVELOPMENT_DYNAMIC_RANGE, FUJI_DYNAMIC_RANGE_SETTING, FUJI_FILM_MODE};
use super::*;
use crate::decode::style::tests::{SLONG, UNDEFINED, ascii, fuji_note, ifd_bytes, long, short};

/// Build a synthetic JPEG with APP1 EXIF, optional APP2 ICC payload,
/// and a SOF0 header for testing [`jpeg_scan_meta`] and
/// [`fujifilm_external_jpeg_from_meta`].
#[allow(clippy::too_many_arguments)]
fn ext_test_jpeg(
    make: &str,
    model: &str,
    software: Option<&str>,
    orientation: u16,
    dt: Option<&str>,
    color_space: Option<u16>,
    note: Vec<u8>,
    icc: Option<&[u8]>,
    dims: (u16, u16),
) -> Vec<u8> {
    let mut ifd0_entries = vec![
        ascii(TAG_MAKE, make),
        ascii(TAG_MODEL, model),
        short(TAG_ORIENTATION, orientation),
    ];
    if let Some(sw) = software {
        ifd0_entries.push(ascii(TAG_SOFTWARE, sw));
    }
    let ifd0_placeholder = {
        let mut tmp = ifd0_entries.clone();
        tmp.push(long(TAG_EXIF_IFD, 0));
        ifd_bytes(8, &tmp)
    };
    let exif_at = 8 + ifd0_placeholder.len();
    ifd0_entries.push(long(TAG_EXIF_IFD, exif_at as u32));

    let mut exif_entries = Vec::new();
    if let Some(dt) = dt {
        exif_entries.push(ascii(TAG_DATE_TIME_ORIGINAL, dt));
    }
    if let Some(cs) = color_space {
        exif_entries.push(short(TAG_COLOR_SPACE, cs));
    }
    exif_entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));

    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend(ifd_bytes(8, &ifd0_entries));
    tiff.extend(ifd_bytes(exif_at, &exif_entries));

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(tiff);

    let mut jpeg = vec![0xff, 0xd8];
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    jpeg.extend(app1);
    if let Some(icc_bytes) = icc {
        let mut app2 = b"ICC_PROFILE\0\x01\x01".to_vec();
        app2.extend_from_slice(icc_bytes);
        jpeg.extend_from_slice(&[0xff, 0xe2]);
        jpeg.extend_from_slice(&((app2.len() + 2) as u16).to_be_bytes());
        jpeg.extend(app2);
    }
    // SOF0: precision(1) + height(2) + width(2) + components(1)
    jpeg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x08, 0x08]);
    jpeg.extend_from_slice(&dims.1.to_be_bytes());
    jpeg.extend_from_slice(&dims.0.to_be_bytes());
    jpeg.push(3);
    jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
    jpeg
}

fn scan_meta(jpeg: &[u8]) -> JpegMeta {
    let mut c = Cursor::new(jpeg);
    jpeg_scan_meta(&mut c, 0, jpeg.len() as u64).unwrap()
}

#[test]
fn fujifilm_external_jpeg_validates_and_reads_lowered_lift() {
    // Raw embedded JPEG: X-H2, Astia, Manual DR200 (lift 1.0), WB Auto.
    let raw_note = fuji_note(&[
        short(FUJI_FILM_MODE, 0x130),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
        short(FUJI_WHITE_BALANCE, 0),
    ]);
    let raw_jpeg = ext_test_jpeg(
        "FUJIFILM",
        "X-H2",
        Some("Digital Camera X-H2 Ver5.30"),
        1,
        Some("2026:03:01 12:00:00"),
        Some(1),
        raw_note,
        None,
        (7728, 5152),
    );
    let raw_meta = scan_meta(&raw_jpeg);

    // Valid external JPEG: Classic Neg., lowered DR100 (lift None), same WB & shot.
    let ext_note = fuji_note(&[
        short(FUJI_FILM_MODE, 0x800),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        short(FUJI_WHITE_BALANCE, 0),
    ]);
    let ok_jpeg = ext_test_jpeg(
        "FUJIFILM",
        "X-H2",
        Some("Digital Camera X-H2 Ver5.30"),
        1,
        Some("2026:03:01 12:00:00"),
        Some(1),
        ext_note.clone(),
        None,
        (7728, 5152),
    );
    let got = fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&ok_jpeg))
        .unwrap()
        .expect("valid external JPEG");
    assert_eq!(
        got.style.group_key().as_deref(),
        Some("Fujifilm Classic Neg.")
    );
    assert!(got.style.is_fixed());
    assert_eq!(got.lift, Some(0.0));

    // Orientation-swapped matching aspect ratio (portrait 6 with swapped SOF dims) passes.
    let rotated_ok = ext_test_jpeg(
        "FUJIFILM",
        "X-H2",
        Some("Digital Camera X-H2 Ver5.30"),
        6,
        Some("2026:03:01 12:00:00"),
        Some(1),
        ext_note.clone(),
        None,
        (5152, 7728),
    );
    assert!(
        fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&rotated_ok))
            .unwrap()
            .is_some()
    );

    // Rejections: model, DateTimeOriginal, third-party Software, ColorSpace,
    // ASCII Adobe RGB ICC, UTF-16BE Display P3 ICC, cropped aspect ratio, mismatched WB.
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "wrong model",
            ext_test_jpeg(
                "FUJIFILM",
                "X-T5",
                Some("Digital Camera X-T5 Ver1.00"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                ext_note.clone(),
                None,
                (7728, 5152),
            ),
        ),
        (
            "wrong DateTimeOriginal",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:01"),
                Some(1),
                ext_note.clone(),
                None,
                (7728, 5152),
            ),
        ),
        (
            "third-party software",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Adobe Photoshop Lightroom Classic 14.0"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                ext_note.clone(),
                None,
                (7728, 5152),
            ),
        ),
        (
            "AdobeRGB ColorSpace",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(65535),
                ext_note.clone(),
                None,
                (7728, 5152),
            ),
        ),
        (
            "ASCII Adobe RGB ICC",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                ext_note.clone(),
                Some(b"desc....Adobe RGB (1998)"),
                (7728, 5152),
            ),
        ),
        (
            "UTF-16BE Display P3 ICC",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                ext_note.clone(),
                Some(b"\0D\0i\0s\0p\0l\0a\0y\0 \0P\x003"),
                (7728, 5152),
            ),
        ),
        (
            "cropped 16:9 aspect ratio",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                ext_note.clone(),
                None,
                (7728, 4347),
            ),
        ),
        (
            "different base WB",
            ext_test_jpeg(
                "FUJIFILM",
                "X-H2",
                Some("Digital Camera X-H2 Ver5.30"),
                1,
                Some("2026:03:01 12:00:00"),
                Some(1),
                fuji_note(&[
                    short(FUJI_FILM_MODE, 0x800),
                    short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                    short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                    short(FUJI_WHITE_BALANCE, 0x100),
                ]),
                None,
                (7728, 5152),
            ),
        ),
    ];
    for (why, jpeg) in cases {
        assert_eq!(
            fujifilm_external_jpeg_from_meta("X-H2", &raw_meta, &scan_meta(&jpeg)).unwrap(),
            None,
            "{why} should be rejected"
        );
    }
}

/// Only a JPEG the camera signed is taken: not one an editor saved,
/// whatever its name, one with no Software, or one signed as another
/// body.
#[test]
fn an_external_jpeg_is_signed_by_its_camera() {
    for (model, version) in [
        ("X-T2", "Ver1.10"),
        ("X-T4", "Ver2.12"),
        ("X100VI", "Ver1.21"),
        ("GFX100S II", "Ver1.20"),
    ] {
        let software = format!("Digital Camera {model} {version}");
        assert!(is_camera_software(&software, model), "{software}");
    }
    let jpeg = |software: Option<&str>| {
        scan_meta(&ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            software,
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            fuji_note(&[
                short(FUJI_FILM_MODE, 0x130),
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                short(FUJI_WHITE_BALANCE, 0),
            ]),
            None,
            (7728, 5152),
        ))
    };
    let signed = jpeg(Some("Digital Camera X-H2 Ver5.30"));
    let taken = |software| {
        fujifilm_external_jpeg_from_meta("X-H2", &signed, &jpeg(software))
            .unwrap()
            .is_some()
    };
    assert!(taken(Some("Digital Camera X-H2 Ver5.33")));
    for software in [
        None,
        Some("Windows Photo Editor 10.0.10011.16384"),
        Some("digiKam-8.4.0"),
        Some("Pixelmator Pro 3.6"),
        Some("SILKYPIX Developer Studio"),
        Some("Adobe Photoshop Lightroom Classic 14.0"),
        Some("Digital Camera X-H2S Ver5.30"),
        Some("Digital Camera"),
    ] {
        assert!(!taken(software), "{software:?}");
    }
}

/// A RAF of an X-H2, `jpeg` embedded and its own size given in its
/// metadata as height, then width.
fn ext_test_raf(jpeg: &[u8], (w, h): (u16, u16)) -> Vec<u8> {
    let mut raf = vec![0u8; RAF_HEAD];
    raf[..RAF_MAGIC.len()].copy_from_slice(RAF_MAGIC);
    raf[RAF_MODEL.start..RAF_MODEL.start + 4].copy_from_slice(b"X-H2");
    let mut section = 1u32.to_be_bytes().to_vec();
    section.extend([0x01, 0x11, 0x00, 0x04]);
    section.extend(h.to_be_bytes());
    section.extend(w.to_be_bytes());
    let words = [
        RAF_HEAD as u32,
        jpeg.len() as u32,
        (RAF_HEAD + jpeg.len()) as u32,
        section.len() as u32,
    ];
    for (at, word) in (84..).step_by(4).zip(words) {
        raf[at..at + 4].copy_from_slice(&word.to_be_bytes());
    }
    raf.extend(jpeg);
    raf.extend(section);
    raf
}

/// A JPEG beside a raw is taken from half the embedded one's size
/// each way up to the raw's own, read from the RAF, and no smaller
/// or larger.
#[test]
fn an_external_jpeg_is_no_larger_than_the_raw_nor_far_smaller_than_its_own() {
    let jpeg = |film: u16, dims| {
        ext_test_jpeg(
            "FUJIFILM",
            "X-H2",
            Some("Digital Camera X-H2 Ver5.30"),
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            fuji_note(&[
                short(FUJI_FILM_MODE, film),
                short(FUJI_DYNAMIC_RANGE_SETTING, 1),
                short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
                short(FUJI_WHITE_BALANCE, 0),
            ]),
            None,
            dims,
        )
    };
    let dir = std::env::temp_dir().join(format!("greycard-ext-size-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (raw, beside) = (dir.join("a.RAF"), dir.join("a.jpg"));
    std::fs::write(&raw, ext_test_raf(&jpeg(0x130, (4416, 2944)), (7728, 5152))).unwrap();
    for (dims, taken) in [
        ((7728, 5152), true),
        ((3888, 2592), true),
        ((2208, 1472), true),
        ((2100, 1400), false),
        ((300, 200), false),
        ((7734, 5156), false),
        ((60000, 40000), false),
    ] {
        std::fs::write(&beside, jpeg(0x800, dims)).unwrap();
        let got = read_fujifilm_external_jpeg(&raw, &beside).unwrap();
        assert_eq!(got.is_some(), taken, "{dims:?}");
    }
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn fujifilm_external_jpeg_respects_wb_shift_in_raw_rules() {
    let shift_tag = |r: i32, b: i32| {
        let mut bytes = Vec::with_capacity(8);
        bytes.extend_from_slice(&(r * 20).to_le_bytes());
        bytes.extend_from_slice(&(b * 20).to_le_bytes());
        (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, bytes)
    };
    let make_meta = |model: &str, film: u16, shift: (i32, i32)| {
        let note = fuji_note(&[
            short(FUJI_FILM_MODE, film),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
            short(FUJI_WHITE_BALANCE, 0),
            shift_tag(shift.0, shift.1),
        ]);
        scan_meta(&ext_test_jpeg(
            "FUJIFILM",
            model,
            Some(&format!("Digital Camera {model} Ver1.00")),
            1,
            Some("2026:03:01 12:00:00"),
            Some(1),
            note,
            None,
            (6000, 4000),
        ))
    };

    // X-H2 (FUJI_SHIFT_IN_RAW): unshifted raw + shifted ext -> shift belongs to the look.
    let raw0 = make_meta("X-H2", 0x130, (0, 0));
    let ext_shifted = make_meta("X-H2", 0x800, (2, -3));
    let got = fujifilm_external_jpeg_from_meta("X-H2", &raw0, &ext_shifted)
        .unwrap()
        .expect("unshifted raw + shifted external JPEG");
    assert_eq!(got.style.recipe.as_deref(), Some("WB R+2 B-3"));
    assert!(!got.style.is_fixed());

    // X-H2: shifted raw + different external shift -> rejected.
    let raw_shifted = make_meta("X-H2", 0x130, (1, -1));
    assert_eq!(
        fujifilm_external_jpeg_from_meta("X-H2", &raw_shifted, &ext_shifted).unwrap(),
        None
    );

    // X-H2: shifted raw + identical external shift -> accepted, shift stays out of look.
    let ext_same = make_meta("X-H2", 0x800, (1, -1));
    let got = fujifilm_external_jpeg_from_meta("X-H2", &raw_shifted, &ext_same)
        .unwrap()
        .expect("matching shift on FUJI_SHIFT_IN_RAW");
    assert_eq!(got.style.recipe, None);
    assert!(got.style.is_fixed());

    // X-T3 (not in FUJI_SHIFT_IN_RAW): shifted raw + different ext -> accepted, shift in look.
    let xt3_raw = make_meta("X-T3", 0x130, (1, -1));
    let xt3_ext = make_meta("X-T3", 0x800, (2, -3));
    let got = fujifilm_external_jpeg_from_meta("X-T3", &xt3_raw, &xt3_ext)
        .unwrap()
        .expect("non-FUJI_SHIFT_IN_RAW body");
    assert_eq!(got.style.recipe.as_deref(), Some("WB R+2 B-3"));
}

#[test]
fn jpeg_scan_meta_reads_both_buffered_head_and_seek_fallback() {
    let note = fuji_note(&[short(FUJI_FILM_MODE, 0x800)]);
    let base = ext_test_jpeg(
        "FUJIFILM",
        "X-H2",
        None,
        1,
        Some("2026:03:01 12:00:00"),
        Some(1),
        note,
        None,
        (7728, 5152),
    );
    // Fast path: all markers within JPEG_HEAD (160 KB).
    let fast = scan_meta(&base);
    assert!(fast.exif.is_some());
    assert_eq!(fast.dims, Some((7728, 5152)));

    // Seek fallback: insert 3 × 60 KB dummy APP0 segments before SOF0 so
    // SOF0 sits past JPEG_HEAD (160 KB) while EXIF is in the head.
    let sof_pos = base.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    let mut big = base[..sof_pos].to_vec();
    for _ in 0..3 {
        let payload_len = 60_000usize;
        big.extend_from_slice(&[0xff, 0xe0]);
        big.extend_from_slice(&((payload_len + 2) as u16).to_be_bytes());
        big.resize(big.len() + payload_len, 0);
    }
    big.extend_from_slice(&base[sof_pos..]);
    assert!(big.len() as u64 > JPEG_HEAD);
    let fallback = scan_meta(&big);
    assert_eq!(fallback.exif, fast.exif);
    assert_eq!(fallback.dims, Some((7728, 5152)));
}
