//! What the tests of more than one part of the export share.

use std::path::Path;

use greycard_core::exif::Rights;

use super::format::Format;
use crate::export::jxl_tests;

/// The profile a written file carries, read as the format allows:
/// the image crate reads none out of a TIFF, whose bytes hold it
/// whole, so there it is looked for among them.
pub(super) fn embedded(path: &Path, format: Format, want: &[u8]) -> Option<Vec<u8>> {
    match format {
        Format::Tiff | Format::Tiff8 => {
            let bytes = std::fs::read(path).unwrap();
            bytes
                .windows(want.len())
                .any(|b| b == want)
                .then(|| want.to_vec())
        }
        Format::JpegXl => jxl_tests::open(&std::fs::read(path).unwrap()).1,
        _ => {
            let mut decoder = image::ImageReader::open(path)
                .unwrap()
                .into_decoder()
                .unwrap();
            image::ImageDecoder::icc_profile(&mut decoder).unwrap()
        }
    }
}

/// A frame's words as hard as they come: XML's specials, quotes,
/// non-Latin text, and a long caption of several lines.
pub(super) fn framed() -> Rights {
    Rights::default()
        .with_frame(
            "Fish & <chips> \"to go\"",
            &format!(
                "Boats & nets at <dusk>;\nline two: 港の夕暮れ, Ελλάδα\n{}",
                "and the long tail of it. ".repeat(30)
            ),
            ["Bryggen & quay", "Bergen", "Vestland", "Norge \"NO\""],
        )
        .with_keywords(["harbor & <quay>", "港の夕暮れ"])
        .with_marks(4, "Purple")
}

/// A directory of this test's own, removed when the guard drops.
pub(super) fn scratch(name: &str) -> greycard_core::testing::Scratch {
    greycard_core::testing::Scratch::new(name)
}
