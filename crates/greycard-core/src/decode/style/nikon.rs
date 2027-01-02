//! Nikon's Picture Control, and the zone its World Time says.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/nikonmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The layout of the second and third versions of the
//! Picture Control record follows ExifTool's
//! `lib/Image/ExifTool/Nikon.pm` (PictureControl2 and
//! PictureControl3), copyright Phil Harvey, distributed under the same
//! terms as Perl (the GPL or the Artistic License).

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::camera_style::{Adaptive, CameraStyle, Maker};
use super::tiff::{
    Field, TAG_MAKE, Tiff, c_string, find, int_tag, maker_note, tiff_ifd0, u16_of, u32_of,
};
use crate::error::Result;

// Nikon. The maker note is "Nikon\0", a version, two spare bytes and a
// TIFF of its own, whose offsets count from that TIFF's header. Tag
// numbers and values are exiv2's (its Nikon3 and NikonPc groups).

pub(super) const NIKON_ACTIVE_D_LIGHTING: u16 = 0x0022;
pub(super) const NIKON_PICTURE_CONTROL: u16 = 0x0023;
const NIKON_VIGNETTE_CONTROL: u16 = 0x002a;
const NIKON_SCENE_MODE: u16 = 0x008f;
const NIKON_VARI_PROGRAM: u16 = 0x00ab;

/// What the reader takes from a Picture Control record.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PictureControl {
    /// The control's name as the camera writes it: "STANDARD",
    /// "NEUTRAL", "AUTO", or a custom control's own name.
    name: String,
    /// The preset a custom control was built on; the name again for a
    /// preset.
    base: String,
    /// Whether the control's contrast or saturation is set to Auto,
    /// which the camera then picks per scene; `None` for a record too
    /// short to say.
    auto_adjust: Option<bool>,
}

/// The Picture Control record, maker note tag 0x0023. Three layouts:
/// version 1 ("0100") as exiv2's NikonPc table reads it, the name at 4,
/// the base at 24, contrast at 51 and saturation at 53; version 2
/// ("0200") with the name and base where version 1 has them and the
/// adjustments two bytes apart, contrast at 55 and saturation at 59;
/// version 3 ("0300", "0310") with the version written twice, the name
/// at 8, the base at 28, contrast at 63 and saturation at 67. An
/// adjustment's byte is its step plus 0x80, with 0x00 for Auto, 0x01 a
/// custom curve and 0xff not applicable. `None` for a version the
/// reader does not know or a record too short to hold the names.
fn nikon_picture_control(pc: &[u8]) -> Option<PictureControl> {
    let (name, base, contrast, saturation) = match pc.get(..2)? {
        b"01" => (4, 24, 51, 53),
        b"02" => (4, 24, 55, 59),
        b"03" => (8, 28, 63, 67),
        _ => return None,
    };
    let text = |at: usize| pc.get(at..at + 20).map(c_string);
    let auto_adjust = match (pc.get(contrast), pc.get(saturation)) {
        (Some(&c), Some(&s)) => Some(c == 0 || s == 0),
        _ => None,
    };
    Some(PictureControl {
        name: text(name)?,
        base: text(base)?,
        auto_adjust,
    })
}

/// A Picture Control name in the case the other makers' styles are
/// written in: "STANDARD" to "Standard", "RICH TONE PORTRAIT" to "Rich
/// Tone Portrait".
fn nikon_title(name: &str) -> String {
    name.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The IFD of a Nikon type 3 note: "Nikon\0", a version, two spare
/// bytes, and a TIFF header whose offsets count from itself. `None` for
/// any other note, the older bodies' type 1 among them ("Nikon\0\x01\0"
/// and an IFD with no TIFF header, the first Coolpix raws), which holds
/// none of the tags read here. An error is a note whose IFD runs past
/// the file.
pub(in crate::decode) fn nikon_note_ifd<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<Option<Vec<Field>>> {
    if note.count < 18 {
        return Ok(None);
    }
    let head = tiff.read_at(note.at, 18)?;
    let endian = match (&head[..6], &head[10..12]) {
        (b"Nikon\0", b"II") => Endian::Little,
        (b"Nikon\0", b"MM") => Endian::Big,
        _ => return Ok(None),
    };
    let base = note.at + 10;
    let first = u64::from(u32_of(endian, &head[14..18]));
    Ok(Some(tiff.ifd(base + first, base, endian)?))
}

/// Nikon's World Time, maker note tag 0x0024: the time zone in minutes
/// east of UTC, a signed 16-bit word in the note's byte order, at 0;
/// daylight saving at 2 (1 adds an hour); the date's display format at
/// 3, not read. Layout as exiv2's NikonWt group and ExifTool's
/// WorldTime, checked against Z6III files whose standard
/// `OffsetTimeOriginal` says the same zone.
pub(super) const NIKON_WORLD_TIME: u16 = 0x0024;

/// The capture's zone, in minutes east of UTC, from a World Time
/// record ([`NIKON_WORLD_TIME`]) read in `endian`. `None` for a record
/// under three bytes, a daylight saving byte that is neither 0 nor 1,
/// and a zone, the daylight hour added, that no place keeps: not a
/// multiple of 15 minutes, or outside -12:00 to +14:00.
pub(crate) fn nikon_world_time(record: &[u8], endian: Endian) -> Option<i32> {
    let zone = i32::from(u16_of(endian, record.get(..2)?) as i16);
    let daylight = match record.get(2)? {
        0 => 0,
        1 => 60,
        _ => return None,
    };
    let offset = zone + daylight;
    (offset % 15 == 0 && (-12 * 60..=14 * 60).contains(&offset)).then_some(offset)
}

/// The capture's zone a NEF's maker note keeps in its World Time
/// ([`nikon_world_time`]), in minutes east of UTC; `None` for a file
/// that is not TIFF-based, is not a Nikon's, or whose note has no
/// record of a zone a place keeps. Read with the style's bounded walk,
/// no decode. An error is a TIFF or a note that is damaged.
pub(crate) fn nikon_zone_stream(file: impl Read + Seek) -> Result<Option<i32>> {
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(None);
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    if Maker::from_make(&make) != Maker::Nikon {
        return Ok(None);
    }
    let Some(note) = maker_note(&mut tiff, &ifd0, endian)? else {
        return Ok(None);
    };
    let Some(ifd) = nikon_note_ifd(&mut tiff, &note)? else {
        return Ok(None);
    };
    // BYTE or UNDEFINED, as the cameras write it: a record of another
    // type is not one whose bytes we know the order of.
    let Some(record) = find(&ifd, NIKON_WORLD_TIME).filter(|f| matches!(f.typ, 1 | 7)) else {
        return Ok(None);
    };
    Ok(tiff
        .bytes(&record)
        .and_then(|b| nikon_world_time(&b, record.endian)))
}

pub(super) fn nikon_from_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Nikon);
    let Some(ifd) = nikon_note_ifd(tiff, note)? else {
        return Ok(style);
    };

    let pc = find(&ifd, NIKON_PICTURE_CONTROL)
        .and_then(|f| tiff.bytes(&f))
        .and_then(|b| nikon_picture_control(&b));
    if let Some(pc) = pc.as_ref().filter(|pc| !pc.name.is_empty()) {
        // Auto adapts the hue and tone to the scene, so it and a
        // custom control built on it are not fixed. A custom control
        // is as fixed as the preset it was built on, and one whose
        // base is not written cannot be told.
        let auto = |s: &str| s.eq_ignore_ascii_case("AUTO");
        if pc.name == pc.base {
            style.style = Some(nikon_title(&pc.name));
            style.style_fixed = !auto(&pc.name);
        } else {
            style.style = Some(pc.name.clone());
            style.style_fixed = !pc.base.is_empty() && !auto(&pc.base);
            style.base = (!pc.base.is_empty()).then(|| nikon_title(&pc.base));
        }
    }

    // 0 Off, 1 Low, 3 Normal, 5 High, 7 Extra High, 65535 Auto.
    const ADL: &str = "Active D-Lighting";
    style
        .adaptive
        .push(match int_tag(tiff, &ifd, NIKON_ACTIVE_D_LIGHTING) {
            Some(0) => Adaptive::known(ADL, false),
            Some(1 | 3 | 5 | 7 | 65535) => Adaptive::known(ADL, true),
            _ => Adaptive::unknown(ADL),
        });
    // Contrast or saturation at Auto bends the control per scene the
    // way Active D-Lighting does.
    const AUTO_ADJUST: &str = "Auto Contrast or Saturation";
    style.adaptive.push(match pc.and_then(|pc| pc.auto_adjust) {
        Some(on) => Adaptive::known(AUTO_ADJUST, on),
        None => Adaptive::unknown(AUTO_ADJUST),
    });
    // The scene mode, and the program the consumer bodies write when
    // the dial is on Auto, a scene or an effect ("AUTO", "PORTRAIT"):
    // either renders in place of the Picture Control. Text, empty or
    // left out when the dial is on P, A, S or M.
    for (tag, name) in [
        (NIKON_SCENE_MODE, "Scene Mode"),
        (NIKON_VARI_PROGRAM, "Auto, Scene or Effects Program"),
    ] {
        let on = match find(&ifd, tag) {
            None => Some(false),
            Some(f) => tiff.ascii(&f).map(|t| !t.is_empty()),
        };
        style.adaptive.push(
            match on {
                Some(on) => Adaptive::known(name, on),
                None => Adaptive::unknown(name),
            }
            .replacing(),
        );
    }

    // 0 Off, 1 Low, 3 Normal, 5 High.
    style.peripheral_correction = match int_tag(tiff, &ifd, NIKON_VIGNETTE_CONTROL) {
        Some(0) => Some(false),
        Some(1 | 3 | 5) => Some(true),
        _ => None,
    };

    Ok(style)
}

#[cfg(test)]
mod tests;
