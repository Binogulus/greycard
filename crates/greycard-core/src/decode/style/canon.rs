//! Canon's Picture Style and capture modes, from a CR3's boxes.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/canonmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors.

use std::io::{Read, Seek};

use ::rawler::formats::bmff::{BmffError, FileBox};
use ::rawler::formats::tiff::Value;
use ::rawler::formats::tiff::reader::TiffReader;

use super::camera_style::{Adaptive, CameraStyle, Maker};
use super::tiff::{i16_at, i32_at};
use crate::error::{Error, Result};

/// rawler's BMFF error prints its I/O case as a DNG write failure, so
/// say what was being read and what the I/O error was.
pub(in crate::decode) fn boxes_error(e: BmffError) -> Error {
    Error::Decode(match e {
        BmffError::Io(io) => format!("reading the CR3 boxes: {io}"),
        BmffError::Parse(what) => format!("reading the CR3 boxes: {what}"),
    })
}

// Canon. The maker note tags and array indexes are exiv2's (its
// CanonPr, CanonLiOp and CanonVigCor2 groups), each checked against
// exiv2's output on CR3s from the R5, R5 II, R6, R6 II, R6 III, R7 and R8.

/// ProcessingInfo, an int16s array; PictureStyle is element 10.
pub(super) const CANON_PROCESSING_INFO: u16 = 0x00a0;
pub(super) const CANON_PICTURE_STYLE: usize = 10;
/// PictureStyleUserDef: the base preset of User Def. 1, 2 and 3.
pub(super) const CANON_PICTURE_STYLE_USER_DEF: u16 = 0x4008;
/// VignettingCorr2, an int32s array; PeripheralLightingSetting is
/// element 5.
pub(super) const CANON_VIGNETTING_CORR2: u16 = 0x4016;
pub(super) const CANON_PERIPHERAL_LIGHTING: usize = 5;
/// LightingOpt, an int32s array.
pub(super) const CANON_LIGHTING_OPT: u16 = 0x4018;
pub(super) const CANON_PERIPHERAL_ILLUMINATION: usize = 1;
pub(super) const CANON_AUTO_LIGHTING_OPTIMIZER: usize = 2;
pub(super) const CANON_HIGHLIGHT_TONE_PRIORITY: usize = 3;

/// A Canon Picture Style code as exiv2 names it, and whether the style
/// renders every frame the same way.
fn canon_style_name(code: i64) -> (String, bool) {
    let name = match code {
        0x00 => "None",
        0x01 => "Standard",
        0x02 => "Portrait",
        0x03 => "High Saturation",
        0x04 => "Adobe RGB",
        0x05 => "Low Saturation",
        0x06 => "CM Set 1",
        0x07 => "CM Set 2",
        0x21 => "User Def. 1",
        0x22 => "User Def. 2",
        0x23 => "User Def. 3",
        0x41 => "PC 1",
        0x42 => "PC 2",
        0x43 => "PC 3",
        0x81 => "Standard",
        0x82 => "Portrait",
        0x83 => "Landscape",
        0x84 => "Neutral",
        0x85 => "Faithful",
        0x86 => "Monochrome",
        0x87 => "Auto",
        0x88 => "Fine Detail",
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), code != 0x87)
}

/// FileInfo, an int16s array; BracketMode is element 3 (0 off, 1 AEB,
/// 2 FEB, 3 ISO, 4 WB) and ShutterMode element 23 (0 mechanical,
/// 1 electronic first curtain, 2 electronic).
const CANON_FILE_INFO: u16 = 0x0093;
const CANON_BRACKET_MODE: usize = 3;
const CANON_SHUTTER_MODE: usize = 23;
/// LightingOpt's LongExposureNoiseReduction (0 off, 1 auto, 2 on) and
/// DualPixelRaw (0 off, 1 on).
const CANON_LONG_EXPOSURE_NR: usize = 4;
const CANON_DUAL_PIXEL_RAW: usize = 11;
/// HDRInfo, an int32s array; HDR is element 1 (0 off).
const CANON_HDR_INFO: u16 = 0x4025;
const CANON_HDR: usize = 1;
/// AspectInfo, an int32u array: the aspect, then the frame's width
/// and height.
const CANON_ASPECT_INFO: u16 = 0x009a;

/// The capture modes a CR3's maker note records that can change where
/// its sensor clips, and the bracket it was set to, each `None` when
/// the note does not say. Indexes as exiv2's CanonFi, CanonLiOp, and
/// CanonHdr groups and its AspectInfo, checked against exiv2 on R6 II and R5 II files. Public
/// only as what [`canon_modes_of_note`] answers, for the fuzz target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CanonModes {
    pub(crate) shutter: Option<i64>,
    pub(crate) highlight_tone_priority: Option<i64>,
    pub(crate) long_exposure_nr: Option<i64>,
    pub(crate) dual_pixel_raw: Option<i64>,
    pub(crate) hdr: Option<i64>,
    pub(crate) bracket: Option<i64>,
    /// The aspect code, the width, and the height.
    pub(crate) aspect: Option<(i64, i64, i64)>,
}

/// [`CanonModes`] of a CR3 in `file`; `None` when it has no maker
/// note or one [`canon_modes_of_note`] refuses. The note's bytes are
/// read again through that checked reader, the path the fuzz target
/// takes, not through the TIFF rawler made of them on its walk.
pub(crate) fn canon_modes(mut file: impl Read + Seek) -> Option<CanonModes> {
    let filebox = FileBox::parse(&mut file).ok()?;
    canon_modes_of_note(&filebox.moov.cr3desc?.cmt3.data)
}

/// [`CanonModes`] of a CMT3 box's contents, a TIFF, checked
/// ([`note_fits`]) and then read as rawler reads the box: what
/// [`canon_modes`] reads a CR3's note by, and what the fuzz target
/// reaches.
pub fn canon_modes_of_note(bytes: &[u8]) -> Option<CanonModes> {
    if !note_fits(bytes) {
        return None;
    }
    let note =
        ::rawler::formats::tiff::GenericTiffReader::new_with_buffer(bytes, 0, 0, None).ok()?;
    Some(modes_of(&note))
}

/// Whether a TIFF's first directory and every value it points to lie
/// inside `bytes`, and it points to no other directory: rawler's
/// reader sizes a value by the count it is given, so a count past the
/// buffer asks it for gigabytes before it reads a byte. Offsets are
/// summed in u64, so none wraps on a 32-bit target.
fn note_fits(bytes: &[u8]) -> bool {
    let range = |at: u64, len: u64| {
        let start = usize::try_from(at).ok()?;
        let end = usize::try_from(at.checked_add(len)?).ok()?;
        bytes.get(start..end)
    };
    let u16_at = |at: u64, le: bool| {
        let b: [u8; 2] = range(at, 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: u64, le: bool| {
        let b: [u8; 4] = range(at, 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let le = match bytes.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return false,
    };
    let fits = || -> Option<bool> {
        let ifd = u64::from(u32_at(4, le)?);
        let n = u64::from(u16_at(ifd, le)?);
        for k in 0..n {
            let e = ifd + 2 + 12 * k;
            let size: u64 = match u16_at(e + 2, le)? {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => return Some(false),
            };
            let len = size * u64::from(u32_at(e + 4, le)?);
            if len > 4 {
                let at = u64::from(u32_at(e + 8, le)?);
                if at + len > bytes.len() as u64 {
                    return Some(false);
                }
            }
            // A directory (type 13, or a tag rawler follows: SubIFDs,
            // the Exif pointer) points to another: none in a note we
            // read, so no walk of offsets it was not given.
            if u16_at(e + 2, le)? == 13 || matches!(u16_at(e, le)?, 0x014a | 0x8769) {
                return Some(false);
            }
        }
        Some(u32_at(ifd + 2 + 12 * n, le)? == 0)
    };
    fits().unwrap_or(false)
}

/// Whether a CR3's camera was set to bracket its exposures, by the
/// shutter and the aperture or by the ISO; `None` where its note does
/// not say.
pub(crate) fn canon_brackets(file: impl Read + Seek) -> Option<bool> {
    brackets_of(&canon_modes(file)?)
}

fn brackets_of(modes: &CanonModes) -> Option<bool> {
    match modes.bracket? {
        1 | 3 => Some(true),
        0 | 2 | 4 => Some(false),
        _ => None,
    }
}

/// The modes read off a Canon maker note.
fn modes_of(note: &::rawler::formats::tiff::GenericTiffReader) -> CanonModes {
    let at = |tag, index, read: fn(&Value, usize) -> Option<i64>| {
        note.get_entry(tag).and_then(|e| read(&e.value, index))
    };
    let long = |index| {
        note.get_entry(CANON_ASPECT_INFO)
            .and_then(|e| i32_at(&e.value, index))
    };
    CanonModes {
        shutter: at(CANON_FILE_INFO, CANON_SHUTTER_MODE, i16_at),
        highlight_tone_priority: at(CANON_LIGHTING_OPT, CANON_HIGHLIGHT_TONE_PRIORITY, i32_at),
        long_exposure_nr: at(CANON_LIGHTING_OPT, CANON_LONG_EXPOSURE_NR, i32_at),
        dual_pixel_raw: at(CANON_LIGHTING_OPT, CANON_DUAL_PIXEL_RAW, i32_at),
        hdr: at(CANON_HDR_INFO, CANON_HDR, i32_at),
        bracket: at(CANON_FILE_INFO, CANON_BRACKET_MODE, i16_at),
        aspect: long(0)
            .zip(long(1))
            .zip(long(2))
            .map(|((a, w), h)| (a, w, h)),
    }
}

pub(super) fn canon_cr3(mut file: impl Read + Seek) -> Result<CameraStyle> {
    let filebox = FileBox::parse(&mut file).map_err(boxes_error)?;
    let Some(desc) = filebox.moov.cr3desc else {
        return Ok(CameraStyle::bare(Maker::Canon));
    };
    Ok(canon_from_note(&desc.cmt3.tiff))
}

/// The settings in a Canon maker note, a CR3's CMT3 box.
pub(super) fn canon_from_note(note: &impl TiffReader) -> CameraStyle {
    let mut style = CameraStyle::bare(Maker::Canon);

    let code = note
        .get_entry(CANON_PROCESSING_INFO)
        .and_then(|e| i16_at(&e.value, CANON_PICTURE_STYLE));
    if let Some(code) = code {
        let (name, mut fixed) = canon_style_name(code);
        if (0x21..=0x23).contains(&code) {
            let base = note
                .get_entry(CANON_PICTURE_STYLE_USER_DEF)
                .and_then(|e| i16_at(&e.value, (code - 0x21) as usize))
                .map(canon_style_name);
            // A user style is as fixed as the preset it was built on.
            fixed = base.as_ref().is_some_and(|(_, f)| *f);
            style.base = base.map(|(n, _)| n);
        }
        if code != 0 {
            style.style = Some(name);
            style.style_fixed = fixed;
        }
    }

    let opt = |index| {
        note.get_entry(CANON_LIGHTING_OPT)
            .and_then(|e| i32_at(&e.value, index))
    };
    // 0 Standard, 1 Low, 2 Strong, 3 Off.
    const ALO: &str = "Auto Lighting Optimizer";
    style
        .adaptive
        .push(match opt(CANON_AUTO_LIGHTING_OPTIMIZER) {
            Some(0..=2) => Adaptive::known(ALO, true),
            Some(3) => Adaptive::known(ALO, false),
            _ => Adaptive::unknown(ALO),
        });
    // 0 Off, 1 On.
    const HTP: &str = "Highlight Tone Priority";
    style
        .adaptive
        .push(match opt(CANON_HIGHLIGHT_TONE_PRIORITY) {
            Some(0) => Adaptive::known(HTP, false),
            Some(1) => Adaptive::known(HTP, true),
            _ => Adaptive::unknown(HTP),
        });

    // The R-series bodies write the lens correction they applied in
    // VignettingCorr2 and leave LightingOpt's older flag at Off; that
    // flag is the answer only where VignettingCorr2 is missing.
    let vig2 = note
        .get_entry(CANON_VIGNETTING_CORR2)
        .and_then(|e| i32_at(&e.value, CANON_PERIPHERAL_LIGHTING));
    let lio = note
        .get_entry(CANON_LIGHTING_OPT)
        .and_then(|e| i32_at(&e.value, CANON_PERIPHERAL_ILLUMINATION));
    style.peripheral_correction = match vig2.or(lio) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    style
}

#[cfg(test)]
mod tests;
