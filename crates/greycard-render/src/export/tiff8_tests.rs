//! The 8-bit TIFF: the PNG's pixels, dither and all, in the 16-bit
//! TIFF's file, with its tags and its profile.

use super::grey_tests::scratch;
use super::*;
use ::rawler::formats::tiff::reader::TiffReader;
use ::rawler::formats::tiff::{GenericTiffReader, IFD, Value};
use ::rawler::tags::{ExifTag, TiffCommonTag};
use std::path::PathBuf;

/// A ramp of one stop across, dark, so the dither has levels to work
/// between, with black and white columns at its ends.
fn ramp(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = i % w;
        let v = 0.004 * 2f32.powf(x as f32 / (w - 1) as f32);
        *px = match x {
            0 => [0.0; 3],
            _ if x == w - 1 => [8.0; 3],
            _ => [1.0, 0.25, 0.4].map(|c| c * v),
        };
    }
    image
}

fn written(
    dir: &Path,
    image: &WorkingImage,
    settings: &Settings,
    metadata: Option<&RawMetadata>,
) -> PathBuf {
    let rendered = render(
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
    );
    let path = dir.join(format!(
        "{}-{}.{}",
        settings.format.name().replace(' ', "_"),
        settings.space.name().replace(' ', "_"),
        settings.format.extension()
    ));
    let origin = Origin {
        source_name: Some("IMG_0001.CR3".into()),
        edit: Some(greycard_edit::Edit::default().to_json()),
        ..Default::default()
    };
    write(&rendered, settings, &path, metadata, &origin).unwrap();
    path
}

fn ifds(path: &Path) -> (IFD, Option<IFD>) {
    let bytes = std::fs::read(path).unwrap();
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    let root = reader.root_ifd().clone();
    let exif = root.get_sub_ifd(TiffCommonTag::ExifIFDPointer).cloned();
    (root, exif)
}

/// The written file is 8 bits a sample, three samples in color and one
/// in grey, and reads back the PNG export of the same edit pixel for
/// pixel: the same dither, black and white exact.
#[test]
fn an_8_bit_tiff_is_the_png_s_pixels() {
    let dir = scratch("tiff8-pixels");
    let (w, h) = (300, 40);
    let image = ramp(w, h);
    for space in [Space::Srgb, Space::ProPhotoRgb, Space::GreyGamma22] {
        let at = |format| Settings {
            format,
            space: space.into(),
            ..Settings::default()
        };
        let path = written(&dir, &image, &at(Format::Tiff8), None);
        let tiff = image::open(&path).unwrap();
        let png = image::open(written(&dir, &image, &at(Format::Png), None)).unwrap();
        let (color, channels) = if space.is_grey() {
            (image::ColorType::L8, 1)
        } else {
            (image::ColorType::Rgb8, 3)
        };
        assert_eq!(tiff.color(), color, "{}", space.name());
        assert_eq!(png.color(), color);
        assert!(tiff.as_bytes() == png.as_bytes(), "{}", space.name());
        // Dithered, not rounded: rows of a ramp across differ.
        let row = w * channels;
        let p = tiff.as_bytes();
        assert!((1..h).any(|y| p[y * row..(y + 1) * row] != p[..row]));
        // Black and white are exact in every row.
        for y in 0..h {
            let line = &p[y * row..(y + 1) * row];
            assert!(line[..channels].iter().all(|&v| v == 0), "{}", space.name());
            assert!(line[row - channels..].iter().all(|&v| v == 255));
        }
        let (root, _) = ifds(&path);
        let bits = root.get_entry(TiffCommonTag::BitsPerSample).unwrap();
        assert_eq!(bits.count(), channels as u32);
        assert!((0..channels).all(|i| bits.force_u16(i) == 8));
        let spp = root.get_entry(TiffCommonTag::SamplesPerPixel).unwrap();
        assert_eq!(spp.force_u16(0), channels as u16);
    }
    crate::testing::remove_dir_retry(&dir);
}

/// The 8-bit TIFF carries what the 16-bit one does: the same tags in
/// each directory, the same profile, the same EXIF and XMP but for its
/// samples' size and the moment it was written.
#[test]
fn an_8_bit_tiff_carries_the_16_bit_one_s_tags() {
    let dir = scratch("tiff8-tags");
    let image = ramp(64, 300);
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let rights = Rights {
        author: Some("A. Author".into()),
        copyright: Some("(c) A. Author".into()),
        caption: Some("A caption".into()),
        city: Some("A city".into()),
        ..Rights::default()
    };
    // Where they lie, and the moment of writing, differ; nothing else.
    let placed = [
        u16::from(TiffCommonTag::BitsPerSample),
        TiffCommonTag::StripOffsets.into(),
        TiffCommonTag::StripByteCounts.into(),
        TiffCommonTag::ExifIFDPointer.into(),
        ExifTag::GPSInfo.into(),
        ExifTag::ModifyDate.into(),
        ExifTag::OffsetTime.into(),
        exif::XMP_TAG,
    ];
    let kept = |ifd: &IFD| -> Vec<(u16, Value)> {
        ifd.entries()
            .values()
            .filter(|e| !placed.contains(&e.tag))
            .map(|e| (e.tag, e.value.clone()))
            .collect()
    };
    let tag_ids = |ifd: &IFD| -> Vec<u16> { ifd.entries().keys().copied().collect() };
    for space in [Space::Srgb, Space::ProPhotoRgb, Space::GreyGamma22] {
        let at = |format| Settings {
            format,
            space: space.into(),
            rights: rights.clone(),
            ..Settings::default()
        };
        let eight = ifds(&written(&dir, &image, &at(Format::Tiff8), Some(&metadata)));
        let sixteen = ifds(&written(&dir, &image, &at(Format::Tiff), Some(&metadata)));
        let (e8, e16) = (eight.1.expect("EXIF"), sixteen.1.expect("EXIF"));
        assert_eq!(tag_ids(&eight.0), tag_ids(&sixteen.0), "{}", space.name());
        assert_eq!(tag_ids(&e8), tag_ids(&e16), "{}", space.name());
        assert_eq!(kept(&eight.0), kept(&sixteen.0), "{}", space.name());
        assert_eq!(kept(&e8), kept(&e16), "{}", space.name());
        let icc = |root: &IFD| match &root.get_entry(ExifTag::IccProfile).unwrap().value {
            Value::Undefined(v) => v.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(icc(&eight.0), space.icc().unwrap(), "{}", space.name());
        assert_eq!(icc(&eight.0), icc(&sixteen.0));
        // The XMP is the 16-bit file's but for the format's name and the
        // moment it was written.
        let xmp = |root: &IFD| match &root.get_entry(exif::XMP_TAG).unwrap().value {
            Value::Byte(v) => String::from_utf8(v.clone()).unwrap(),
            other => panic!("{other:?}"),
        };
        let undated = |s: String| -> String {
            s.lines()
                .filter(|l| !l.contains("Date"))
                .collect::<Vec<_>>()
                .join("\n")
                .replace("TIFF 8-bit", "TIFF 16-bit")
        };
        let x8 = xmp(&eight.0);
        assert!(x8.contains("TIFF 8-bit"), "{x8}");
        assert!(x8.contains("A caption") && x8.contains("A city"), "{x8}");
        assert_eq!(undated(x8), undated(xmp(&sixteen.0)), "{}", space.name());
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A `.tif` named on the command line is the 16-bit TIFF, unless the
/// sheet asks for the 8-bit one; every other extension is its own.
#[test]
fn a_tif_path_keeps_the_sheet_s_8_bit_tiff() {
    let tif = Path::new("out.TIFF");
    assert_eq!(Format::from_path(tif), Some(Format::Tiff));
    assert_eq!(Format::Tiff8.over_path(tif), Format::Tiff8);
    assert_eq!(Format::Tiff.over_path(tif), Format::Tiff);
    assert_eq!(Format::Jpeg.over_path(tif), Format::Tiff);
    assert_eq!(Format::Tiff8.over_path(Path::new("a.png")), Format::Png);
    assert_eq!(Format::Tiff8.over_path(Path::new("set/")), Format::Tiff8);
    assert_eq!(Format::from_name("TIFF 8-bit"), Some(Format::Tiff8));
    assert_eq!(Format::Tiff8.extension(), "tif");
}
