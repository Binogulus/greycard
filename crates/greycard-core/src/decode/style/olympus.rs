//! Olympus's and OM System's Picture Mode.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/olympusmn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The Tone Level and Stacked Image tags follow
//! ExifTool's `lib/Image/ExifTool/Olympus.pm` (ToneLevel,
//! StackedImage), copyright Phil Harvey, distributed under the same
//! terms as Perl (the GPL or the Artistic License).

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::camera_style::{Adaptive, CameraStyle, Maker};
use super::tiff::{Field, Tiff, find, int_tag};
use crate::error::Result;

// Olympus and OM System. An ORF's maker note is in its Exif IFD, in one
// of three forms: "OM SYSTEM", three NULs, the byte order and a version
// (16 bytes), or "OLYMPUS", a NUL, the byte order and a version (12
// bytes), each an IFD after the header with offsets from the note's
// start; or the first bodies' "OLYMP", a NUL and a version (8 bytes),
// an IFD in the file's byte order with offsets from the file's start.
// The settings are in the note's Camera Settings sub-IFD. Tag numbers
// and values are exiv2's (its Olympus2 and OlympusCs groups), checked
// against exiv2's output on OM-1 and OM-5 files; the Tone Level and
// Stacked Image layouts, which exiv2 does not name, are ExifTool's.

pub(in crate::decode) const OLYMPUS_CAMERA_SETTINGS: u16 = 0x2020;
pub(super) const OLYMPUS_SCENE_MODE: u16 = 0x0509;
pub(super) const OLYMPUS_SHADING_COMPENSATION: u16 = 0x050c;
pub(super) const OLYMPUS_GRADATION: u16 = 0x050f;
pub(super) const OLYMPUS_PICTURE_MODE: u16 = 0x0520;
const OLYMPUS_BW_FILTER: u16 = 0x0525;
const OLYMPUS_PICTURE_TONE: u16 = 0x0526;
pub(super) const OLYMPUS_ART_FILTER: u16 = 0x0529;
const OLYMPUS_MAGIC_FILTER: u16 = 0x052c;
pub(super) const OLYMPUS_TONE_LEVEL: u16 = 0x052e;
pub(super) const OLYMPUS_STACKED_IMAGE: u16 = 0x0804;

/// A Picture Mode code by exiv2's name for it, and whether it renders
/// every frame the same way. i-Enhance picks its colors by the scene
/// and e-Portrait smooths the skin it finds, as Canon's Auto adapts;
/// Color Creator and the Color and Monochrome Profiles are the user's
/// own, with no preset the file names as their base, as a Nikon custom
/// control with no base is. ExifTool's 8 (Underwater) and 17 (Art
/// Mode) exiv2 does not name.
fn olympus_mode_name(code: i64) -> (String, bool) {
    let (name, fixed) = match code {
        1 => ("Vivid", true),
        2 => ("Natural", true),
        3 => ("Muted", true),
        4 => ("Portrait", true),
        5 => ("i-Enhance", false),
        6 => ("e-Portrait", false),
        7 => ("Color Creator", false),
        9 => ("Color Profile 1", false),
        10 => ("Color Profile 2", false),
        11 => ("Color Profile 3", false),
        12 => ("Monochrome Profile 1", false),
        13 => ("Monochrome Profile 2", false),
        14 => ("Monochrome Profile 3", false),
        256 => ("Monotone", true),
        512 => ("Sepia", true),
        _ => return (format!("Unknown ({code})"), false),
    };
    (name.to_string(), fixed)
}

/// Monotone's color filter and toning by exiv2's names, 1 the neutral
/// one and 0 not applicable.
fn olympus_filter_name(code: i64) -> Option<&'static str> {
    Some(match code {
        1 => "Neutral",
        2 => "Yellow",
        3 => "Orange",
        4 => "Red",
        5 => "Green",
        _ => return None,
    })
}

fn olympus_tone_name(code: i64) -> Option<&'static str> {
    Some(match code {
        1 => "Neutral",
        2 => "Sepia",
        3 => "Blue",
        4 => "Purple",
        5 => "Green",
        _ => return None,
    })
}

/// Whether an Art Filter or Magic Filter code is one exiv2 names (0 is
/// Off).
fn olympus_filter_named(code: i64) -> bool {
    matches!(code, 0..=6 | 9 | 10 | 12..=29 | 31..=41)
}

/// Whether a Scene Mode code is one exiv2 names (0 is Standard, no
/// scene).
fn olympus_scene_named(code: i64) -> bool {
    matches!(code, 0 | 6..=20 | 22..=50)
}

/// An Olympus note's main IFD, the base its offsets count from, and its
/// byte order; `None` for a note of no header the reader knows.
pub(in crate::decode) fn olympus_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
) -> Result<Option<(Vec<Field>, u64, Endian)>> {
    let head = tiff.read_at(note.at, (note.count as u64).min(16))?;
    let order = |b: &[u8]| match b {
        b"II" => Some(Endian::Little),
        b"MM" => Some(Endian::Big),
        _ => None,
    };
    // Where the IFD is, the offsets' base and the byte order.
    let (at, base, endian) = if head.len() >= 16 && head.starts_with(b"OM SYSTEM\0\0\0") {
        match order(&head[12..14]) {
            Some(e) => (note.at + 16, note.at, e),
            None => return Ok(None),
        }
    } else if head.len() >= 12 && head.starts_with(b"OLYMPUS\0") {
        match order(&head[8..10]) {
            Some(e) => (note.at + 12, note.at, e),
            None => return Ok(None),
        }
    } else if head.len() >= 8 && head.starts_with(b"OLYMP\0") {
        (note.at + 8, 0, note.endian)
    } else {
        return Ok(None);
    };
    Ok(Some((tiff.ifd(at, base, endian)?, base, endian)))
}

/// A sub-IFD of an Olympus note by its tag: an offset (IFD or LONG), or
/// the older bodies' UNDEFINED block that is the IFD itself. `None`
/// when the note has no such entry.
pub(in crate::decode) fn olympus_sub<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    (ifd, base, endian): &(Vec<Field>, u64, Endian),
    tag: u16,
) -> Result<Option<Vec<Field>>> {
    let at = match find(ifd, tag) {
        Some(f) if f.typ == 7 && f.count > 4 => f.at,
        Some(f) if matches!(f.typ, 4 | 13) => match tiff.int(&f) {
            Some(offset) => base + offset as u64,
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    Ok(Some(tiff.ifd(at, *base, *endian)?))
}

pub(super) fn olympus_from_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    note: &Field,
    maker: Maker,
) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(maker);
    let Some(main) = olympus_note(tiff, note)? else {
        return Ok(style);
    };
    // A note without Camera Settings is a maker with no style, as a
    // Nikon type 1 note is.
    let Some(cs) = olympus_sub(tiff, &main, OLYMPUS_CAMERA_SETTINGS)? else {
        return Ok(style);
    };
    let int = |tiff: &mut Tiff<R>, tag| int_tag(tiff, &cs, tag);
    let ints = |tiff: &mut Tiff<R>, tag| find(&cs, tag).and_then(|f| tiff.ints(&f));
    // A tag exiv2 types int16s, read as one whatever type the file
    // declares, so a SHORT's 0xffff is -1 as an SSHORT's is.
    let i16s = |tiff: &mut Tiff<R>, tag| {
        ints(tiff, tag).map(|v| v.into_iter().map(|n| n as i16 as i64).collect::<Vec<_>>())
    };

    if let Some(code) = int(tiff, OLYMPUS_PICTURE_MODE) {
        let (mut name, mut fixed) = olympus_mode_name(code);
        // Monotone's filter and toning are part of the style, as a
        // Fujifilm monochrome simulation's filter is: "Monotone + Red
        // Filter + Sepia Tone". One the reader cannot name leaves the
        // style unfixed.
        if code == 256 {
            let filter = int(tiff, OLYMPUS_BW_FILTER).and_then(olympus_filter_name);
            let tone = int(tiff, OLYMPUS_PICTURE_TONE).and_then(olympus_tone_name);
            match (filter, tone) {
                (Some(filter), Some(tone)) => {
                    if filter != "Neutral" {
                        name.push_str(&format!(" + {filter} Filter"));
                    }
                    if tone != "Neutral" {
                        name.push_str(&format!(" + {tone} Tone"));
                    }
                }
                _ => fixed = false,
            }
        }
        style.style = Some(name);
        style.style_fixed = fixed;
    }

    // Gradation: three values and, on the newer bodies, a fourth.
    // Normal is "0 -1 1", Low Key "-1 -1 1" and High Key "1 -1 1", each
    // a tone curve on the Picture Mode; the fourth is 0 for the user's
    // choice (exiv2's "User-Selected") and 1 for the camera's
    // ("Auto-Override"). Gradation Auto is "0 -1 1 1" (an OM-1's): the
    // camera bending the tone per frame, so on whatever key it names.
    // A value exiv2 does not name and a note without the tag are not
    // known.
    const GRADATION: &str = "Gradation";
    style
        .adaptive
        .push(match i16s(tiff, OLYMPUS_GRADATION).as_deref() {
            Some([a, -1, 1] | [a, -1, 1, 0]) if (-1..=1).contains(a) => {
                Adaptive::known(GRADATION, *a != 0)
            }
            Some([a, -1, 1, 1]) if (-1..=1).contains(a) => Adaptive::known(GRADATION, true),
            _ => Adaptive::unknown(GRADATION),
        });
    // The Art Filter (Pop Art, Grainy Film, Dramatic Tone and the rest)
    // and the compacts' Magic Filter, from one table, drawn over the
    // Picture Mode; the first value is the filter, 0 for Off. The
    // bodies without one do not write the tag.
    for (tag, name) in [
        (OLYMPUS_ART_FILTER, "Art Filter"),
        (OLYMPUS_MAGIC_FILTER, "Magic Filter"),
    ] {
        style.adaptive.push(
            match find(&cs, tag).map(|f| tiff.int(&f)) {
                None | Some(Some(0)) => Adaptive::known(name, false),
                Some(Some(v)) if olympus_filter_named(v) => Adaptive::known(name, true),
                Some(_) => Adaptive::unknown(name),
            }
            .replacing(),
        );
    }
    // 0 Standard; every other is a scene mode, which renders in place
    // of the Picture Mode.
    const SCENE: &str = "Scene Mode";
    style.adaptive.push(
        match int(tiff, OLYMPUS_SCENE_MODE) {
            Some(0) => Adaptive::known(SCENE, false),
            Some(v) if olympus_scene_named(v) => Adaptive::known(SCENE, true),
            _ => Adaptive::unknown(SCENE),
        }
        .replacing(),
    );
    // Two 32-bit words, "0 0" for a single frame; anything else is a
    // frame the camera merged from several (in-camera HDR, Live ND,
    // Live Composite, a focus stack, high resolution). exiv2 does not
    // name the tag; the layout is ExifTool's (StackedImage). The bodies
    // without the modes do not write it.
    const STACKED: &str = "Stacked Image";
    style.adaptive.push(
        match find(&cs, OLYMPUS_STACKED_IMAGE).map(|f| tiff.ints(&f)) {
            None => Adaptive::known(STACKED, false),
            Some(Some(v)) if v.len() == 2 => Adaptive::known(STACKED, v != [0, 0]),
            Some(_) => Adaptive::unknown(STACKED),
        }
        .replacing(),
    );
    // Highlight and shadow control: groups of four, a kind (-31999
    // highlights, -31998 shadows, -31997 midtones), the step, its least
    // and most; a step off zero is a tone tweak on the Picture Mode,
    // listed only when moved, as Fujifilm's tones are. The layout is
    // ExifTool's (ToneLevel).
    if let Some(levels) = i16s(tiff, OLYMPUS_TONE_LEVEL) {
        for (kind, name) in [
            (-31999, "Highlight Tone"),
            (-31998, "Shadow Tone"),
            (-31997, "Midtone"),
        ] {
            let moved = levels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|g| g[0] == kind && g[1] != 0);
            if moved {
                style.adaptive.push(Adaptive::known(name, true));
            }
        }
    }

    // 0 Off, 1 On.
    style.peripheral_correction = match int(tiff, OLYMPUS_SHADING_COMPENSATION) {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    };

    Ok(style)
}

#[cfg(test)]
mod tests;
