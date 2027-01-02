//! The lens a maker note names.
//!
//! The tag numbers follow exiv2's `src/panasonicmn_int.cpp` and
//! `src/olympusmn_int.cpp` at <https://github.com/Exiv2/exiv2>,
//! GPL-2.0-or-later, copyright the Exiv2 authors.

use std::io::{Read, Seek};

use super::camera_style::Maker;
use super::olympus::{olympus_note, olympus_sub};
use super::panasonic::panasonic_jpeg_note;
use super::tiff::{Field, TAG_DNG_VERSION, TAG_MAKE, Tiff, find, maker_note, tiff_ifd0};
use crate::error::Result;

// The lens a maker note names. A Panasonic body before the RW2's
// Camera IFD, and an Olympus or OM System body, may name its lens only
// there: Panasonic's LensType (ASCII, 0x0051, in the main note), and
// Olympus's LensModel (ASCII, 0x0203, in the note's Equipment sub-IFD,
// 0x2010). Tag numbers are exiv2's (its Panasonic and OlympusEq
// groups).

pub(super) const PANASONIC_LENS_TYPE: u16 = 0x0051;
pub(super) const OLYMPUS_EQUIPMENT: u16 = 0x2010;
pub(super) const OLYMPUS_LENS_MODEL: u16 = 0x0203;
/// TIFF's ASCII, the type both lens names are written as.
pub(super) const TYPE_ASCII: u16 = 2;

/// The lens a Panasonic RW2's or an Olympus or OM System ORF's maker
/// note names, as the camera wrote it; `None` for another maker's
/// file, a DNG (whose note, if it came along, counts its offsets from
/// a file that is gone), a note that names none, or a name that is not
/// one ([`a_lens_name`]). Read with the style's bounded walk, no
/// decode. An error is a TIFF or a note that is damaged.
pub(crate) fn maker_note_lens_stream(file: impl Read + Seek) -> Result<Option<String>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(None);
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let name = match Maker::from_make(&make) {
        Maker::Panasonic => match maker_note(&mut tiff, &ifd0, endian)? {
            Some(note) => panasonic_lens(&mut tiff, &note)?,
            None => match panasonic_jpeg_note(&mut tiff, &ifd0)? {
                Some((mut inner, note)) => panasonic_lens(&mut inner, &note)?,
                None => None,
            },
        },
        Maker::Olympus | Maker::OmDigital => match maker_note(&mut tiff, &ifd0, endian)? {
            Some(note) => olympus_lens(&mut tiff, &note)?,
            None => None,
        },
        _ => None,
    };
    Ok(name.filter(|n| a_lens_name(n)))
}

fn panasonic_lens<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<Option<String>> {
    let head = tiff.read_at(note.at, 12.min(note.count as u64))?;
    if !head.starts_with(b"Panasonic\0") {
        return Ok(None);
    }
    let ifd = tiff.ifd(note.at + 12, 0, note.endian)?;
    Ok(find(&ifd, PANASONIC_LENS_TYPE)
        .filter(|f| f.typ == TYPE_ASCII)
        .and_then(|f| tiff.ascii(&f)))
}

fn olympus_lens<R: Read + Seek>(tiff: &mut Tiff<R>, note: &Field) -> Result<Option<String>> {
    let Some(main) = olympus_note(tiff, note)? else {
        return Ok(None);
    };
    let Some(eq) = olympus_sub(tiff, &main, OLYMPUS_EQUIPMENT)? else {
        return Ok(None);
    };
    Ok(find(&eq, OLYMPUS_LENS_MODEL)
        .filter(|f| f.typ == TYPE_ASCII)
        .and_then(|f| tiff.ascii(&f)))
}

/// Whether a maker note's text is a lens's name: printable ASCII with
/// a letter and a digit (every lens's name gives its focal length).
/// A body with no lens that speaks to it writes nothing, spaces, or a
/// word ("None"), and a damaged note writes bytes; none of these is a
/// name for the lens database to look up or an export to carry.
fn a_lens_name(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
        && s.bytes().any(|b| b.is_ascii_alphabetic())
        && s.bytes().any(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    use super::super::tests::{ifd_bytes, lens_entry, orf_lensed, raw_file, rw2_lensed};

    fn lens_of(bytes: Vec<u8>) -> Option<String> {
        maker_note_lens_stream(Cursor::new(bytes)).unwrap()
    }

    /// A Panasonic's LensType is read from the note in its JPEG's EXIF,
    /// or from one in the file's own Exif IFD, and an Olympus's or an
    /// OM System's LensModel from its note's Equipment, trailing spaces
    /// trimmed.
    #[test]
    fn a_maker_notes_lens_is_read_where_each_maker_writes_it() {
        let m17 = Some("OLYMPUS M.17mm F2.8".to_string());
        assert_eq!(lens_of(rw2_lensed(b"OLYMPUS M.17mm F2.8")), m17);
        let sigma = b"24-70mm F2.8 DG DN | Art 019          ";
        assert_eq!(
            lens_of(rw2_lensed(sigma)).as_deref(),
            Some("24-70mm F2.8 DG DN | Art 019")
        );
        let own = raw_file("Panasonic", |at| {
            let mut note = b"Panasonic\0\0\0".to_vec();
            note.extend(ifd_bytes(
                at + 12,
                &[lens_entry(PANASONIC_LENS_TYPE, b"LUMIX G 20/F1.7 II")],
            ));
            note
        });
        assert_eq!(lens_of(own).as_deref(), Some("LUMIX G 20/F1.7 II"));
        for make in ["OM Digital Solutions", "OLYMPUS CORPORATION"] {
            let orf = orf_lensed(make, b"OLYMPUS M.17mm F2.8");
            assert_eq!(lens_of(orf), m17, "{make}");
        }
    }

    /// An empty name, spaces, a word, and bytes that are no text name
    /// no lens; another maker's file, and a note of another header,
    /// are not read for one.
    #[test]
    fn a_maker_note_that_names_no_lens_gives_none() {
        for junk in [
            &b""[..],
            b"    ",
            b"None",
            b"-----",
            b"\xff\xfe17mm\x01",
            b"\x07\x0812",
        ] {
            assert_eq!(lens_of(rw2_lensed(junk)), None, "{junk:?}");
            let orf = orf_lensed("OM Digital Solutions", junk);
            assert_eq!(lens_of(orf), None, "{junk:?}");
        }
        assert_eq!(lens_of(orf_lensed("Canon", b"RF50mm F1.8 STM")), None);
        let other = raw_file("Panasonic", |at| {
            let mut note = b"Leica\0\0\0\0\0\0\0".to_vec();
            note.extend(ifd_bytes(
                at + 12,
                &[lens_entry(PANASONIC_LENS_TYPE, b"LUMIX G 20/F1.7 II")],
            ));
            note
        });
        assert_eq!(lens_of(other), None);
        assert_eq!(lens_of(b"not a raw".to_vec()), None);
    }
}
