//! Panasonic's Photo Style, from the JPEG an RW2 embeds.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/panasonicmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The Filter Settings tag follows ExifTool's
//! `lib/Image/ExifTool/Panasonic.pm` (FilterEffect), copyright Phil
//! Harvey, distributed under the same terms as Perl (the GPL or the
//! Artistic License).

use std::io::{Cursor, Read, Seek};

use super::camera_style::{Adaptive, CameraStyle, Maker};
use super::jpeg::{JPEG_HEAD, jpeg_exif, jpeg_head};
use super::tiff::{Field, Tiff, find, int_tag, maker_note, note_error, tiff_ifd0, u32_of};
use crate::error::Result;

// Panasonic. An RW2's own Exif IFD has no maker note; the note is in the
// EXIF of the JPEG the RW2 embeds (IFD0's JpgFromRaw), "Panasonic" and
// three NULs, then an IFD with offsets from that EXIF's TIFF header.
// Tag numbers and values are exiv2's (its Panasonic and PanasonicRaw
// groups).

pub(super) const PANASONIC_JPG_FROM_RAW: u16 = 0x002e;
pub(super) const PANASONIC_SHOOTING_MODE: u16 = 0x001f;
const PANASONIC_INTELLIGENT_EXPOSURE: u16 = 0x005d;
pub(super) const PANASONIC_INTELLIGENT_D_RANGE: u16 = 0x0079;
pub(super) const PANASONIC_PHOTO_STYLE: u16 = 0x0089;
pub(super) const PANASONIC_SHADING_COMPENSATION: u16 = 0x008a;
pub(super) const PANASONIC_HDR: u16 = 0x009e;
const PANASONIC_FILTER_SETTINGS: u16 = 0x00a1;

/// A Photo Style code by exiv2's name for it, and whether it renders
/// every frame the same way. exiv2 calls 0 "NoAuto"; it is the style
/// the intelligent auto modes write, which picks by the scene, and is
/// named Auto here as ExifTool names it. 1 is the camera's Standard and
/// its custom styles alike, which the tag does not tell apart.
fn panasonic_style_name(code: i64) -> (String, bool) {
    let name = match code {
        0 => "Auto",
        1 => "Standard or Custom",
        2 => "Vivid",
        3 => "Natural",
        4 => "Monochrome",
        5 => "Scenery",
        6 => "Portrait",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), code != 0)
}

/// Whether a ShootingMode code is a scene mode or an intelligent auto
/// mode, which render by the scene in place of the Photo Style: every
/// code in exiv2's table but Program, Aperture priority, Shutter-speed
/// priority and Manual. `None` for a code the table does not name.
fn panasonic_scene_mode(code: i64) -> Option<bool> {
    match code {
        6 | 7 | 8 | 11 => Some(false),
        0..=37 | 39 | 41..=46 | 51 | 55 | 57 | 59 | 62..=64 | 66..=90 => Some(true),
        _ => None,
    }
}

/// The settings from the maker note in the EXIF of the JPEG an RW2
/// embeds.
pub(super) fn panasonic_from_jpeg<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
) -> Result<CameraStyle> {
    match panasonic_jpeg_note(tiff, ifd0)? {
        Some((mut inner, note)) => panasonic_from_note(&mut inner, &note),
        None => Ok(CameraStyle::bare(Maker::Panasonic)),
    }
}

/// The EXIF of a JPEG read as a TIFF of its own, and the maker note in
/// it.
type JpegNote = (Tiff<Cursor<Vec<u8>>>, Field);

/// The EXIF of the JPEG an RW2 embeds, and the maker note in it; `None`
/// for an RW2 with no JPEG, or one whose JPEG has no EXIF or no note.
pub(super) fn panasonic_jpeg_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
) -> Result<Option<JpegNote>> {
    let Some(jpeg) = find(ifd0, PANASONIC_JPG_FROM_RAW) else {
        return Ok(None);
    };
    let n = (jpeg.count as u64).min(JPEG_HEAD);
    if jpeg.at.checked_add(n).is_none_or(|end| end > tiff.len) {
        return Err(note_error(format!(
            "{n} bytes at {} run past the end of the file",
            jpeg.at
        )));
    }
    let head = jpeg_head(&mut tiff.r, jpeg.at, n)?;
    let Some(exif) = jpeg_exif(&head) else {
        return Ok(None);
    };
    let mut inner = Tiff::new(Cursor::new(exif.to_vec()))?;
    let (ifd0, endian) = tiff_ifd0(&mut inner)?;
    Ok(maker_note(&mut inner, &ifd0, endian)?.map(|note| (inner, note)))
}

pub(super) fn panasonic_from_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Panasonic);
    let head = tiff.read_at(note.at, 12)?;
    if !head.starts_with(b"Panasonic\0") {
        return Ok(style);
    }
    let ifd = tiff.ifd(note.at + 12, 0, note.endian)?;
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &ifd, tag);

    if let Some(code) = int(tiff, PANASONIC_PHOTO_STYLE) {
        let (name, fixed) = panasonic_style_name(code);
        style.style = Some(name);
        style.style_fixed = fixed;
    }

    // 0 Off, 1 Low, 2 Standard, 3 High. The bodies before Intelligent
    // D-Range called the same tone lift Intelligent Exposure; a body
    // writes one of them, and one that writes neither is not known.
    let level = |name, v: Option<i64>| match v {
        Some(0) => Adaptive::known(name, false),
        Some(1..=3) => Adaptive::known(name, true),
        _ => Adaptive::unknown(name),
    };
    const IDR: &str = "Intelligent D-Range";
    const IEX: &str = "Intelligent Exposure";
    let idr = int(tiff, PANASONIC_INTELLIGENT_D_RANGE);
    let iex = int(tiff, PANASONIC_INTELLIGENT_EXPOSURE);
    match (idr, iex) {
        (None, Some(_)) => style.adaptive.push(level(IEX, iex)),
        (_, None) => style.adaptive.push(level(IDR, idr)),
        (Some(_), Some(_)) => {
            style.adaptive.push(level(IDR, idr));
            style.adaptive.push(level(IEX, iex));
        }
    }
    // 0 Off; 100, 200, 300 the EV, and 32868, 32968, 33068 the same
    // with Auto. The bodies without it do not write the tag.
    const HDR: &str = "HDR";
    style.adaptive.push(
        match int(tiff, PANASONIC_HDR) {
            None | Some(0) => Adaptive::known(HDR, false),
            Some(100 | 200 | 300 | 32868 | 32968 | 33068) => Adaptive::known(HDR, true),
            _ => Adaptive::unknown(HDR),
        }
        .replacing(),
    );
    const SCENE: &str = "Scene or Intelligent Auto Mode";
    style.adaptive.push(
        match int(tiff, PANASONIC_SHOOTING_MODE).and_then(panasonic_scene_mode) {
            Some(on) => Adaptive::known(SCENE, on),
            None => Adaptive::unknown(SCENE),
        }
        .replacing(),
    );
    // The Filter Settings, a creative filter (Expressive, Retro, Toy
    // Effect and the rest) drawn over the Photo Style, usable in P, A,
    // S and M too: two 32-bit words, both zero with no filter. exiv2's
    // table has no entry for the tag; its layout and the zero for off
    // are ExifTool's (FilterEffect), and every body sampled writes
    // zeros but one.
    const FILTER: &str = "Filter Settings";
    let filter = find(&ifd, PANASONIC_FILTER_SETTINGS);
    let words = filter.and_then(|f| {
        let b = tiff.bytes(&f)?;
        (b.len() == 8).then(|| [u32_of(f.endian, &b[..4]), u32_of(f.endian, &b[4..])])
    });
    style.adaptive.push(
        match (filter, words) {
            (None, _) | (_, Some([0, 0])) => Adaptive::known(FILTER, false),
            (Some(_), Some(_)) => Adaptive::known(FILTER, true),
            (Some(_), None) => Adaptive::unknown(FILTER),
        }
        .replacing(),
    );

    // 0 Off, 1 On.
    style.peripheral_correction = match int(tiff, PANASONIC_SHADING_COMPENSATION) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    Ok(style)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{panasonic_base, read_bytes, rw2_bytes, short};
    use super::*;

    /// An RW2: IFD0 with the Make and the camera's JPEG, whose EXIF
    /// holds the Panasonic maker note with these tags.
    fn rw2(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
        read_bytes(rw2_bytes(entries)).unwrap().unwrap()
    }

    fn panasonic_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
        let mut entries: Vec<_> = panasonic_base()
            .into_iter()
            .filter(|e| e.0 != tag)
            .collect();
        entries.extend(entry);
        rw2(&entries)
    }

    #[test]
    fn panasonic_natural_with_idr_off_is_fixed() {
        let s = rw2(&panasonic_base());
        assert_eq!(s.maker, Maker::Panasonic);
        assert_eq!(s.style.as_deref(), Some("Natural"));
        assert_eq!(
            s.adaptive,
            vec![
                Adaptive::known("Intelligent D-Range", false),
                Adaptive::known("HDR", false).replacing(),
                Adaptive::known("Scene or Intelligent Auto Mode", false).replacing(),
                Adaptive::known("Filter Settings", false).replacing(),
            ]
        );
        assert_eq!(s.peripheral_correction, Some(true));
        assert!(s.is_fixed());
        assert_eq!(s.group_key().as_deref(), Some("Panasonic Natural"));
    }

    #[test]
    fn panasonic_idr_hdr_and_the_auto_modes_are_adaptive() {
        let idr = panasonic_with(
            PANASONIC_INTELLIGENT_D_RANGE,
            Some(short(PANASONIC_INTELLIGENT_D_RANGE, 2)),
        );
        assert_eq!(
            idr.adaptive[0],
            Adaptive::known("Intelligent D-Range", true)
        );
        assert!(!idr.is_fixed());
        // A tone lift: the frame stays in the group.
        assert_eq!(idr.group_key().as_deref(), Some("Panasonic Natural"));
        // An older body's Intelligent Exposure in its place.
        let iex = panasonic_with(
            PANASONIC_INTELLIGENT_D_RANGE,
            Some(short(PANASONIC_INTELLIGENT_EXPOSURE, 0)),
        );
        assert_eq!(
            iex.adaptive[0],
            Adaptive::known("Intelligent Exposure", false)
        );
        assert!(iex.is_fixed());
        let neither = panasonic_with(PANASONIC_INTELLIGENT_D_RANGE, None);
        assert_eq!(
            neither.adaptive[0],
            Adaptive::unknown("Intelligent D-Range")
        );
        assert!(!neither.is_fixed());
        let hdr = panasonic_with(PANASONIC_HDR, Some(short(PANASONIC_HDR, 32968)));
        assert!(hdr.adaptive[1].on && hdr.adaptive[1].known);
        assert_eq!(hdr.group_key(), None);
        assert!(panasonic_with(PANASONIC_HDR, None).is_fixed());
        let ia = panasonic_with(
            PANASONIC_SHOOTING_MODE,
            Some(short(PANASONIC_SHOOTING_MODE, 37)),
        );
        assert!(ia.adaptive[2].on && ia.adaptive[2].known);
        assert_eq!(ia.group_key(), None);
        let unnamed = panasonic_with(
            PANASONIC_SHOOTING_MODE,
            Some(short(PANASONIC_SHOOTING_MODE, 60)),
        );
        assert_eq!(
            unnamed.adaptive[2],
            Adaptive::unknown("Scene or Intelligent Auto Mode").replacing()
        );
        assert_eq!(unnamed.group_key(), None);
        for mode in [6, 7, 8, 11] {
            let s = panasonic_with(
                PANASONIC_SHOOTING_MODE,
                Some(short(PANASONIC_SHOOTING_MODE, mode)),
            );
            assert!(s.is_fixed(), "{mode}");
        }
    }

    #[test]
    fn panasonic_filter_settings_take_the_frame_out_of_its_group() {
        const RATIONAL: u16 = 5;
        let words = |a: u32, b: u32| {
            let mut v = a.to_le_bytes().to_vec();
            v.extend_from_slice(&b.to_le_bytes());
            (PANASONIC_FILTER_SETTINGS, RATIONAL, 1, v)
        };
        let off = panasonic_with(PANASONIC_FILTER_SETTINGS, Some(words(0, 0)));
        assert_eq!(
            off.adaptive[3],
            Adaptive::known("Filter Settings", false).replacing()
        );
        assert!(off.is_fixed());
        for (a, b) in [(0, 1), (0, 512), (1, 0)] {
            let on = panasonic_with(PANASONIC_FILTER_SETTINGS, Some(words(a, b)));
            assert_eq!(
                on.adaptive[3],
                Adaptive::known("Filter Settings", true).replacing()
            );
            assert_eq!(on.group_key(), None, "{a} {b}");
        }
        // A value of another size is not known.
        let odd = panasonic_with(
            PANASONIC_FILTER_SETTINGS,
            Some(short(PANASONIC_FILTER_SETTINGS, 0)),
        );
        assert!(!odd.adaptive[3].known);
        assert_eq!(odd.group_key(), None);
    }

    #[test]
    fn panasonic_auto_and_unnamed_styles_are_not_fitted() {
        let style = |code| {
            panasonic_with(
                PANASONIC_PHOTO_STYLE,
                Some(short(PANASONIC_PHOTO_STYLE, code)),
            )
        };
        let auto = style(0);
        assert_eq!(auto.style.as_deref(), Some("Auto"));
        assert_eq!(auto.group_key(), None);
        let unknown = style(20);
        assert_eq!(unknown.style.as_deref(), Some("Unknown (20)"));
        assert_eq!(unknown.group_key(), None);
        assert_eq!(
            style(1).group_key().as_deref(),
            Some("Panasonic Standard or Custom")
        );
    }
}
