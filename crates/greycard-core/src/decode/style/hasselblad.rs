//! Hasselblad's one rendering.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::camera_style::{CameraStyle, Maker};
use super::tiff::{
    Field, TAG_COLOR_SPACE, TAG_DNG_PRIVATE_DATA, TAG_DNG_VERSION, TAG_EXIF_IFD, Tiff, find,
    maker_note, type_size,
};
use crate::error::Result;

/// A Hasselblad raw's style: none named, since its own bodies have one
/// rendering, the camera's, and fixed, with no setting that adapts to
/// the scene ([`CameraStyle::style_fixed`] with no style). The maker
/// note, in which no reader we know of names a rendering setting, is
/// not read past its first bytes. The JPEG's color space is the one
/// choice that changes its colors, so a frame is fixed only where its
/// Exif `ColorSpace` says sRGB (1); any other, or none, leaves it no
/// group.
///
/// `None`, as for a maker not read, for a file that is not one of
/// Hasselblad's own bodies: a DNG, and a body Sony made under the name
/// (the Lunar, Stellar, and HV write an ARW, with Sony's private data in
/// IFD0 and Sony's maker note, whose Creative Style and DRO are theirs).
pub(super) fn hasselblad<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<CameraStyle>> {
    if find(ifd0, TAG_DNG_VERSION).is_some() || find(ifd0, TAG_DNG_PRIVATE_DATA).is_some() {
        return Ok(None);
    }
    if let Some(note) = maker_note(tiff, ifd0, endian)? {
        let n = type_size(note.typ).map_or(0, |s| s.saturating_mul(note.count as u64));
        if tiff.read_at(note.at, n.min(4))?.starts_with(b"SONY") {
            return Ok(None);
        }
    }
    let mut style = CameraStyle::bare(Maker::Hasselblad);
    let Some(at) = find(ifd0, TAG_EXIF_IFD).and_then(|f| tiff.int(&f)) else {
        return Ok(Some(style));
    };
    let exif = tiff.ifd(at as u64, 0, endian)?;
    style.style_fixed = find(&exif, TAG_COLOR_SPACE).and_then(|f| tiff.int(&f)) == Some(1);
    Ok(Some(style))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{LONG, SHORT, UNDEFINED, ascii, ifd_bytes, long, read_bytes};
    use super::super::tiff::{TAG_MAKE, TAG_MAKER_NOTE};
    use super::*;

    /// A Hasselblad raw as a 3FR is laid out where the style is: IFD0
    /// with the Make (and `more`), an Exif IFD with `exif` and a maker
    /// note of the camera's own IFD shape that is never read.
    fn hasselblad_file(
        more: &[(u16, u16, u32, Vec<u8>)],
        exif: &[(u16, u16, u32, Vec<u8>)],
    ) -> Vec<u8> {
        hasselblad_file_with(more, exif, [&[1u8, 0][..], &[0xee; 16]].concat())
    }

    /// [`hasselblad_file`] with the maker note `note`.
    fn hasselblad_file_with(
        more: &[(u16, u16, u32, Vec<u8>)],
        exif: &[(u16, u16, u32, Vec<u8>)],
        note: Vec<u8>,
    ) -> Vec<u8> {
        let ifd0 = |at: u32| {
            let mut entries = vec![ascii(TAG_MAKE, "Hasselblad"), long(TAG_EXIF_IFD, at)];
            entries.extend_from_slice(more);
            ifd_bytes(8, &entries)
        };
        let exif_at = 8 + ifd0(0).len();
        let mut entries = exif.to_vec();
        entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));
        let mut out = b"II*\0".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend(ifd0(exif_at as u32));
        out.extend(ifd_bytes(exif_at, &entries));
        out
    }

    /// A Hasselblad 3FR names no style: its one rendering is fixed,
    /// with nothing adaptive, where its JPEG is sRGB, and its group is
    /// the maker alone, "Hasselblad". Any other color space, or none
    /// said, is no group; a DNG's is its converter's rendering, no
    /// group either.
    #[test]
    fn a_hasselblad_raw_is_of_one_rendering_in_srgb() {
        let space = |v: u16| (TAG_COLOR_SPACE, SHORT, 1, v.to_le_bytes().to_vec());
        let s = read_bytes(hasselblad_file(&[], &[space(1)]))
            .unwrap()
            .unwrap();
        assert_eq!(s.maker, Maker::Hasselblad);
        assert_eq!(s.style, None);
        assert!(s.style_fixed && s.adaptive.is_empty() && s.base.is_none());
        assert_eq!(s.peripheral_correction, None);
        assert_eq!(s.group_key().as_deref(), Some("Hasselblad"));
        assert!(s.is_fixed());
        for exif in [vec![space(0xffff)], vec![space(2)], vec![]] {
            let s = read_bytes(hasselblad_file(&[], &exif)).unwrap().unwrap();
            assert_eq!(
                (s.maker, s.style.as_deref(), s.style_fixed),
                (Maker::Hasselblad, None, false),
                "{exif:?}"
            );
            assert_eq!(s.group_key(), None);
        }
        // Not one of Hasselblad's own bodies, so read as no maker: a
        // DNG, and a Sony-made body's ARW, by Sony's private data in
        // IFD0 or by Sony's maker note, each alone and both.
        let dng = (TAG_DNG_VERSION, 1, 4, vec![1, 4, 0, 0]);
        let sr2 = (
            TAG_DNG_PRIVATE_DATA,
            LONG,
            1,
            4096u32.to_le_bytes().to_vec(),
        );
        let sony = || [&b"SONY DSC \0\0\0"[..], &[0; 14]].concat();
        for (more, note) in [
            (vec![dng], None),
            (vec![sr2.clone()], None),
            (vec![], Some(sony())),
            (vec![sr2], Some(sony())),
        ] {
            let bytes = match note {
                Some(note) => hasselblad_file_with(&more, &[space(1)], note),
                None => hasselblad_file(&more, &[space(1)]),
            };
            assert_eq!(read_bytes(bytes).unwrap(), None, "{more:?}");
        }
        // No Exif IFD at all.
        let bare = {
            let mut out = b"II*\0".to_vec();
            out.extend_from_slice(&8u32.to_le_bytes());
            out.extend(ifd_bytes(8, &[ascii(TAG_MAKE, "Hasselblad")]));
            out
        };
        let s = read_bytes(bare).unwrap().unwrap();
        assert_eq!((s.maker, s.style.as_deref()), (Maker::Hasselblad, None));
        assert_eq!(s.group_key(), None);
    }
}
