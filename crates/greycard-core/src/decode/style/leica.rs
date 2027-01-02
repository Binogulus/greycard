//! Leica's film style, from an M11's own DNG.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::camera_style::{CameraStyle, Maker};
use super::tiff::{
    Field, TAG_DNG_PRIVATE_DATA, TAG_DNG_VERSION, TAG_MODEL, TAG_ORIGINAL_RAW_FILE_NAME, Tiff,
    find, int_tag, maker_note, type_size,
};
use crate::error::Result;

// Leica. An M11 writes a DNG of its own, and its full-size preview is
// the camera's rendering in its film style. The maker note is
// "LEICA\0\x02\0" and an IFD in the file's byte order, offsets from the
// file's start. Neither exiv2 nor any reader we know of names the M11's
// tags; the film style's tag and values are ours, named on an M11's
// frames in each of its five styles, where 0x0411 alone among the
// note's values followed the style and held still for everything else.

/// The bodies whose maker note we know the layout of. Another Leica's
/// note may begin the same way and mean other things by the tag.
const LEICA_STYLED_MODELS: [&str; 1] = ["LEICA M11"];
const LEICA_NOTE_HEAD: &[u8; 8] = b"LEICA\0\x02\0";
/// Four bytes; the style is the first.
const LEICA_FILM_STYLE: u16 = 0x0411;
/// TIFF's BYTE, the film style entry's type.
pub(super) const TYPE_BYTE: u16 = 1;

const TAG_PHOTOMETRIC: u16 = 0x0106;
/// The Photometric of a mosaic: the M11 stores its raw in IFD0.
const PHOTOMETRIC_CFA: i64 = 32803;

/// A film style code as the camera's menu names it, and whether it
/// renders every frame the same way.
fn leica_style_name(code: i64) -> (String, bool) {
    let name = match code {
        1 => "Standard",
        2 => "Vivid",
        3 => "Natural",
        4 => "Monochrom",
        5 => "Monochrom High Contrast",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), true)
}

/// A Leica raw's style: the film style of a body in
/// [`LEICA_STYLED_MODELS`] whose own DNG carries a note of the M11's
/// layout, with no setting that adapts to the scene; the maker and no
/// style for any other, a converter's DNG among them (one whose first
/// IFD is not the mosaic, as a linear DNG's or a preview's is not, or
/// that names the raw it was made from, or carries private data, as a
/// merge of ours does). A film style entry that is not BYTE, or holds
/// no byte, is no style. The in-camera Contrast and Saturation are not
/// read: the Exif tags of those names say only which way a setting
/// moved, not how far, and the note says neither, so a style's group
/// may mix them.
pub(super) fn leica<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Leica);
    let model = find(ifd0, TAG_MODEL).and_then(|f| tiff.ascii(&f));
    if !model.is_some_and(|m| LEICA_STYLED_MODELS.contains(&m.as_str()))
        || find(ifd0, TAG_DNG_VERSION).is_none()
        || int_tag(tiff, ifd0, TAG_PHOTOMETRIC) != Some(PHOTOMETRIC_CFA)
        || find(ifd0, TAG_DNG_PRIVATE_DATA).is_some()
        || find(ifd0, TAG_ORIGINAL_RAW_FILE_NAME).is_some()
    {
        return Ok(style);
    }
    let Some(note) = maker_note(tiff, ifd0, endian)? else {
        return Ok(style);
    };
    let len = type_size(note.typ).map_or(0, |s| s.saturating_mul(note.count as u64));
    if len < LEICA_NOTE_HEAD.len() as u64 || tiff.read_at(note.at, 8)? != LEICA_NOTE_HEAD {
        return Ok(style);
    }
    let ifd = tiff.ifd(note.at + 8, 0, note.endian)?;
    let entry = find(&ifd, LEICA_FILM_STYLE).filter(|f| f.typ == TYPE_BYTE && f.count >= 1);
    if let Some(code) = entry.and_then(|f| tiff.int(&f)) {
        let (name, fixed) = leica_style_name(code);
        style.style = Some(name);
        style.style_fixed = fixed;
    }
    Ok(style)
}

#[cfg(test)]
mod tests;
