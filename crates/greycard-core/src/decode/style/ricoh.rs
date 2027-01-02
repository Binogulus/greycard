//! A Ricoh GR's Image Control.
//!
//! The tags and the note's header follow ExifTool's
//! `lib/Image/ExifTool/Pentax.pm` (ImageTone, DynamicRangeExpansion,
//! ShadowCorrection, LensCorr, ColorInfo) and
//! `lib/Image/ExifTool/MakerNotes.pm` (MakerNoteRicohPentax),
//! copyright Phil Harvey, distributed under the same terms as Perl
//! (the GPL or the Artistic License).

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

use ::rawler::bits::Endian;

use super::camera_style::{Adaptive, AdaptiveValue, CameraStyle, Maker};
use super::tiff::{
    Field, TAG_DNG_PRIVATE_DATA, TAG_DNG_VERSION, TAG_MAKE, TAG_MODEL, TAG_ORIGINAL_RAW_FILE_NAME,
    Tiff, find, maker_note, tiff_ifd0, type_size, u16_of,
};
use crate::decode::rawler_backend::{guarded, half_copy_at};
use crate::error::Result;

// Ricoh. A GR III, GR IIIx, GR III HDF, or GR IV writes a DNG of its
// own, and its preview is the camera's rendering in its Image Control.
// Its maker note is Pentax's: "RICOH\0", the byte order, and an IFD
// whose offsets count from the header's start (ExifTool's
// MakerNoteRicohPentax, `lib/Image/ExifTool/MakerNotes.pm`), or a
// Pentax body's "PENTAX \0" and the byte order before the same IFD.
// The DNG may keep it in IFD0's DNGPrivateData, as a Pentax DNG does,
// or as the Exif IFD's MakerNote; both are looked for, in that order.
// rawler reads neither header in a DNG, so the note is read here.
//
// The tags are Pentax's, after ExifTool (credited in the module's
// header): ImageTone (0x004f), whose values from 256 up name the GR's
// Image Control; DynamicRangeExpansion (0x0069), the GR's Highlight
// Correction; ShadowCorrection (0x0079); LensCorr (0x007d), whose third
// byte is the peripheral illumination correction; and ColorInfo
// (0x0222), whose bytes 16 and 17 are the white balance shift. The
// Image Control's parameters (0x0247), which neither ExifTool nor exiv2
// names, are ours.
//
// Each was settled on a GR III HDF's frames (firmware 2.00) shot with
// one setting moved at a time: Standard, Positive Film, and Negative
// Film's codes; Highlight Correction's bytes, the first whether the
// camera applied it and the second the setting (0 Off, 1 On, 2 Auto);
// Shadow Correction's two bytes, (0, 0) Off, (1, 1) Low, (1, 2) Medium,
// (1, 3) High, (2, 4) Auto; the peripheral correction; and 0x0247 as 22
// signed 16-bit words in the note's byte order, nine of them the
// parameters [`RICOH_PARAMS`] names at their menu's -4 to +4 and 0 at
// the style's default, two that read 0x8000 (does not apply) on those
// three styles, and the rest the same on every frame.
//
// A GR IIIx HDF's frames, one per Image Control in the menu's order,
// twice, confirm all twelve codes. Vivid and Retro write 0x0247 in the
// layout above, their parameters in range; the four monotone styles,
// Bleach Bypass, HDR Tone, and Cross Processing write another we do not
// read, so they are named and never fixed ([`ricoh_style_name`]). No
// frame of that set was at a style's defaults, so that each parameter
// reads 0 at Vivid's and Retro's default is taken from the other three
// styles, not seen. Retro holds a value in word 8, which reads 0x8000
// on the other color styles; what it sets is not known, so it is named
// by its word, and any value but 0 or 0x8000 keeps the frame from
// fixed. `greycard info` with
// `GREYCARD_STYLE_DEBUG=1` prints the bytes all of this is read from
// ([`style_debug_path`]).

/// The models read: every GR from the GR III on. A GR II and older
/// write another maker note, and Ricoh's Pentax bodies are not read.
const RICOH_MODEL_PREFIX: &str = "RICOH GR";
/// The most bytes of a maker note read: a GR III's is tens of KB.
const RICOH_NOTE_MAX: u64 = 1 << 20;
const RICOH_IMAGE_CONTROL: u16 = 0x004f;
const RICOH_HIGHLIGHT_CORRECTION: u16 = 0x0069;
const RICOH_SHADOW_CORRECTION: u16 = 0x0079;
const RICOH_LENS_CORR: u16 = 0x007d;
const RICOH_LENS_CORR_PERIPHERAL: usize = 2;
const RICOH_COLOR_INFO: u16 = 0x0222;
const RICOH_WB_SHIFT_AB: usize = 16;
const RICOH_WB_SHIFT_GM: usize = 17;
const RICOH_IMAGE_CONTROL_PARAMS: u16 = 0x0247;
/// Tags printed beside those read, for a layout to be checked: the
/// Pentax tags that hold a style's parameters on its other bodies
/// (Saturation, Contrast, Sharpness, Hue, High/Low Key, Contrast
/// Highlight and Shadow, Fine Sharpness, the monochrome Filter Effect
/// and Toning, Cross Process, Bleach Bypass Toning, HDR, Clarity).
const RICOH_DEBUG_ALSO: [u16; 15] = [
    0x001f, 0x0020, 0x0021, 0x0067, 0x006c, 0x006d, 0x006e, 0x006f, 0x0070, 0x0073, 0x0074, 0x007b,
    0x007f, 0x0085, 0x0096,
];

/// The Image Control's parameters (0x0247): each one's word, its name
/// as the camera's menu gives it, and whether it may read 0x8000 (does
/// not apply). Words 7 and 8 read 0x8000 on Standard, Positive Film,
/// Negative Film, and Vivid; Retro holds a value in word 8. What either
/// sets is not known, so each is named by its word, and a value in it
/// keeps the frame from fixed as any parameter's does. In any other
/// word 0x8000 has not been seen, and is not read.
const RICOH_PARAMS: [(usize, &str, bool); 11] = [
    (0, "Saturation", false),
    (1, "Hue", false),
    (2, "High/Low Key", false),
    (3, "Contrast", false),
    (4, "Contrast (Highlight)", false),
    (5, "Contrast (Shadow)", false),
    (6, "Sharpness", false),
    (7, "Image Control word 7", true),
    (8, "Image Control word 8", true),
    (9, "Shading", false),
    (10, "Clarity", false),
];
/// A parameter's word when it does not apply to the style.
const RICOH_PARAM_NONE: i64 = -0x8000;
/// The farthest a parameter moves, either way.
const RICOH_PARAM_MAX: i64 = 4;
/// Words 11 to 21 of 0x0247, the same on every frame seen whatever was
/// set: one that differs is something we do not read (a monotone
/// style's Grain, perhaps), so the parameters are not known.
const RICOH_PARAMS_REST: [i64; 11] = [-1, -1, -1, -1, -1, -1, 8, 0, 8, 0, -1];
/// The words of 0x0247.
const RICOH_PARAM_WORDS: usize = RICOH_PARAMS.len() + RICOH_PARAMS_REST.len();

/// An Image Control code as the camera's menu names it, and whether we
/// take it as rendering every frame the same way. Every code is
/// confirmed on a GR's own files. Those whose parameters we read are:
/// Standard (256), Vivid (257), Positive Film (262), Retro (264), and
/// Negative Film (267). The others write their parameters in a layout
/// we do not read, so they are not fixed and form no group: the four
/// monotone styles, Bleach Bypass, and Cross Processing. HDR Tone is
/// never fixed either: it maps each scene's tones its own way. A Custom slot writes its base style's
/// code and parameters, so its frames group with the base's. `None` for
/// a code we have no name for.
fn ricoh_style_name(code: i64) -> Option<(&'static str, bool)> {
    Some(match code {
        256 => ("Standard", true),
        257 => ("Vivid", true),
        258 => ("Monotone", false),
        259 => ("Soft Monotone", false),
        260 => ("Hard Monotone", false),
        261 => ("Hi-Contrast B&W", false),
        262 => ("Positive Film", true),
        263 => ("Bleach Bypass", false),
        264 => ("Retro", true),
        265 => ("HDR Tone", false),
        266 => ("Cross Processing", false),
        267 => ("Negative Film", true),
        _ => return None,
    })
}

/// A GR's maker note, read whole into memory.
struct RicohNote {
    /// Where it was: "DNGPrivateData" or "MakerNote".
    source: &'static str,
    /// The header: "RICOH" or "PENTAX".
    head: &'static str,
    bytes: Vec<u8>,
    endian: Endian,
    /// Where the IFD begins in `bytes`; its offsets count from 0.
    ifd_at: u64,
}

/// The header of a Ricoh or Pentax maker note: its name, byte order,
/// and where its IFD begins.
fn ricoh_note_head(b: &[u8]) -> Option<(&'static str, Endian, u64)> {
    let order = |o: Option<&[u8]>| match o? {
        b"II" => Some(Endian::Little),
        b"MM" => Some(Endian::Big),
        _ => None,
    };
    if b.starts_with(b"RICOH\0") {
        return Some(("RICOH", order(b.get(6..8))?, 8));
    }
    if b.starts_with(b"PENTAX \0") {
        return Some(("PENTAX", order(b.get(8..10))?, 10));
    }
    None
}

/// The first of IFD0's DNGPrivateData and the Exif MakerNote that holds
/// a Ricoh or Pentax maker note, as much of it as [`RICOH_NOTE_MAX`].
fn ricoh_note<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<RicohNote>> {
    for source in ["DNGPrivateData", "MakerNote"] {
        let field = match source {
            "DNGPrivateData" => find(ifd0, TAG_DNG_PRIVATE_DATA),
            _ => maker_note(tiff, ifd0, endian)?,
        };
        let Some(f) = field.filter(|f| matches!(f.typ, 1 | 7)) else {
            continue;
        };
        let len = (f.count as u64)
            .min(RICOH_NOTE_MAX)
            .min(tiff.len.saturating_sub(f.at));
        let Ok(head) = tiff.read_at(f.at, len.min(10)) else {
            continue;
        };
        let Some((name, note_endian, ifd_at)) = ricoh_note_head(&head) else {
            continue;
        };
        return Ok(Some(RicohNote {
            source,
            head: name,
            bytes: tiff.read_at(f.at, len)?,
            endian: note_endian,
            ifd_at,
        }));
    }
    Ok(None)
}

/// A 16-bit value: a SHORT's first, or the first two bytes of a BYTE or
/// UNDEFINED value in the note's byte order.
fn ricoh_u16<R: Read + Seek>(note: &mut Tiff<R>, f: &Field) -> Option<i64> {
    match f.typ {
        3 => note.int(f),
        1 | 7 if f.count >= 2 => note.bytes(f).map(|b| i64::from(u16_of(f.endian, &b))),
        _ => None,
    }
}

/// A value's bytes as signed 16-bit words in the note's byte order,
/// whether it is typed UNDEFINED, as the GR writes 0x0247, or SHORT.
fn ricoh_words<R: Read + Seek>(note: &mut Tiff<R>, f: &Field) -> Option<Vec<i64>> {
    let b = note.bytes(f)?;
    Some(match f.typ {
        1 | 3 | 6 | 7 | 8 => b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i64::from(u16_of(f.endian, c) as i16))
            .collect(),
        _ => return None,
    })
}

/// A GR's style ([`ricoh_from_note`]); `None`, as for a maker not read,
/// for any other body of Ricoh's make (the Pentax ones). The maker and
/// no style for a DNG a converter wrote, one that names the raw it was
/// made from or keeps Adobe's private data, and for a GR's DNG with no
/// maker note we read.
pub(super) fn ricoh<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<CameraStyle>> {
    let model = find(ifd0, TAG_MODEL).and_then(|f| tiff.ascii(&f));
    if !model.is_some_and(|m| m.to_ascii_uppercase().starts_with(RICOH_MODEL_PREFIX)) {
        return Ok(None);
    }
    let mut style = CameraStyle::bare(Maker::Ricoh);
    let adobe = find(ifd0, TAG_DNG_PRIVATE_DATA)
        .filter(|f| matches!(f.typ, 1 | 7) && f.count >= 6)
        .and_then(|f| tiff.read_at(f.at, 6).ok())
        .is_some_and(|b| b == b"Adobe\0");
    if adobe
        || find(ifd0, TAG_DNG_VERSION).is_none()
        || find(ifd0, TAG_ORIGINAL_RAW_FILE_NAME).is_some()
    {
        return Ok(Some(style));
    }
    let Some(note) = ricoh_note(tiff, ifd0, endian)? else {
        return Ok(Some(style));
    };
    let mut note_tiff = Tiff::new(Cursor::new(note.bytes))?;
    let ifd = note_tiff.ifd(note.ifd_at, 0, note.endian)?;
    ricoh_from_note(&mut note_tiff, &ifd, &mut style);
    Ok(Some(style))
}

/// A GR's style from its maker note's bytes alone, header and all, as
/// [`ricoh`] reads it from the DNG: `None` for bytes that do not begin
/// as a Ricoh or Pentax note. For the fuzzer, which reaches the note's
/// reading here without building a DNG around it.
pub fn ricoh_style_of_note(note: &[u8]) -> Result<Option<CameraStyle>> {
    let Some((_, endian, ifd_at)) = ricoh_note_head(note) else {
        return Ok(None);
    };
    let mut style = CameraStyle::bare(Maker::Ricoh);
    let mut note_tiff = Tiff::new(Cursor::new(note))?;
    let ifd = note_tiff.ifd(ifd_at, 0, endian)?;
    ricoh_from_note(&mut note_tiff, &ifd, &mut style);
    Ok(Some(style))
}

/// The Image Control and what bends it, from a GR's maker note IFD.
/// The style is fixed only with its parameters at their defaults, the
/// white balance unshifted, and Highlight and Shadow Correction off;
/// each moved is a tone setting on, which keeps the frame in its
/// style's group, not fixed. A tag missing or a value we cannot name is
/// a setting not known, and the frame is of no group. A code we have no
/// name for is `Unknown (code)`, not fixed.
fn ricoh_from_note<R: Read + Seek>(note: &mut Tiff<R>, ifd: &[Field], style: &mut CameraStyle) {
    if let Some(code) = find(ifd, RICOH_IMAGE_CONTROL).and_then(|f| ricoh_u16(note, &f)) {
        match ricoh_style_name(code) {
            Some((name, fixed)) => {
                style.style = Some(name.to_string());
                style.style_fixed = fixed;
            }
            None => style.style = Some(format!("Unknown ({code})")),
        }
    }
    let ints = |note: &mut Tiff<R>, tag| find(ifd, tag).and_then(|f| note.ints(&f));

    const HC: &str = "Highlight Correction";
    style
        .adaptive
        .push(match ints(note, RICOH_HIGHLIGHT_CORRECTION) {
            // Off; and Auto the camera did not apply, which renders as
            // Off does, as Fujifilm's DR Auto that chose 100% is taken.
            Some(v) if v.starts_with(&[0, 0]) || v.starts_with(&[0, 2]) => {
                Adaptive::known(HC, false)
            }
            Some(v) if v.starts_with(&[1, 1]) => Adaptive::set(HC, AdaptiveValue::Level("On")),
            Some(v) if v.starts_with(&[1, 2]) => Adaptive::set(HC, AdaptiveValue::Level("Auto")),
            _ => Adaptive::unknown(HC),
        });

    const SC: &str = "Shadow Correction";
    let level = |l| Adaptive::set(SC, AdaptiveValue::Level(l));
    style
        .adaptive
        .push(match ints(note, RICOH_SHADOW_CORRECTION).as_deref() {
            Some([0, 0, ..]) => Adaptive::known(SC, false),
            Some([2, 4, ..]) => level("Auto"),
            Some([1, 1, ..]) => level("Low"),
            Some([1, 2, ..]) => level("Medium"),
            Some([1, 3, ..]) => level("High"),
            _ => Adaptive::unknown(SC),
        });

    let words = find(ifd, RICOH_IMAGE_CONTROL_PARAMS).and_then(|f| ricoh_words(note, &f));
    match words {
        Some(w)
            if w.len() >= RICOH_PARAM_WORDS
                && w[RICOH_PARAMS.len()..RICOH_PARAM_WORDS] == RICOH_PARAMS_REST =>
        {
            for (i, name, may_not_apply) in RICOH_PARAMS {
                match w[i] {
                    0 => {}
                    RICOH_PARAM_NONE if may_not_apply => {}
                    v if v.abs() <= RICOH_PARAM_MAX => {
                        let step = AdaptiveValue::Step(v as i32);
                        style.adaptive.push(Adaptive::set(name, step));
                    }
                    _ => style.adaptive.push(Adaptive::unknown(name)),
                }
            }
        }
        _ => style
            .adaptive
            .push(Adaptive::unknown("Image Control parameters")),
    }

    let color = find(ifd, RICOH_COLOR_INFO)
        .filter(|f| matches!(f.typ, 1 | 6 | 7))
        .and_then(|f| note.bytes(&f))
        .filter(|b| b.len() > RICOH_WB_SHIFT_GM);
    match color {
        Some(b) => {
            for (at, name) in [
                (RICOH_WB_SHIFT_AB, "White Balance Shift A-B"),
                (RICOH_WB_SHIFT_GM, "White Balance Shift G-M"),
            ] {
                let v = b[at] as i8;
                if v != 0 {
                    let step = AdaptiveValue::Step(i32::from(v));
                    style.adaptive.push(Adaptive::set(name, step));
                }
            }
        }
        None => style
            .adaptive
            .push(Adaptive::unknown("White Balance Shift")),
    }

    style.peripheral_correction = match ints(note, RICOH_LENS_CORR) {
        Some(v) => match v.get(RICOH_LENS_CORR_PERIPHERAL) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        None => None,
    };
}

/// The lines `greycard info` prints under `GREYCARD_STYLE_DEBUG=1` for a
/// GR's DNG: where its maker note was and the bytes of each tag the
/// reader takes or may, then every entry of the note in short. Empty
/// for a file that is not a GR's; an error is said in a line.
pub fn style_debug_path(path: &Path) -> Vec<String> {
    let read = guarded(
        || half_copy_at(path),
        || style_debug_stream(BufReader::new(File::open(path)?)),
    );
    match read {
        Ok(lines) => lines,
        Err(e) => vec![format!("style debug   unreadable ({e})")],
    }
}

/// [`style_debug_path`] on any seekable source.
pub fn style_debug_stream(file: impl Read + Seek) -> Result<Vec<String>> {
    fn hex(b: &[u8]) -> String {
        b.iter().map(|v| format!("{v:02x}")).collect()
    }
    let mut tiff = Tiff::new(file)?;
    let head = tiff.read_at(0, 2.min(tiff.len))?;
    if head != b"II" && head != b"MM" {
        return Ok(Vec::new());
    }
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    let make = find(&ifd0, TAG_MAKE).and_then(|f| tiff.ascii(&f));
    if Maker::from_make(make.as_deref().unwrap_or_default()) != Maker::Ricoh {
        return Ok(Vec::new());
    }
    let model = find(&ifd0, TAG_MODEL)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    let Some(note) = ricoh_note(&mut tiff, &ifd0, endian)? else {
        let private = find(&ifd0, TAG_DNG_PRIVATE_DATA)
            .and_then(|f| tiff.read_at(f.at, (f.count as u64).min(16)).ok());
        return Ok(vec![format!(
            "style debug   {model}: no Ricoh or Pentax maker note; DNGPrivateData {}",
            private.map_or("absent".into(), |b| hex(&b)),
        )]);
    };
    let len = note.bytes.len();
    let mut nt = Tiff::new(Cursor::new(note.bytes))?;
    let ifd = nt.ifd(note.ifd_at, 0, note.endian)?;
    let order = if note.endian == Endian::Little {
        "II"
    } else {
        "MM"
    };
    let mut read = format!(
        "style debug   {model}: {} {} {order}, {len} bytes, {} entries;",
        note.source,
        note.head,
        ifd.len()
    );
    let value = |nt: &mut Tiff<_>, f: &Field, max: u64| -> String {
        let size = type_size(f.typ).map_or(0, |s| s.saturating_mul(f.count as u64));
        let b = nt.read_at(f.at, size.min(max)).ok();
        b.map_or("out of the note".into(), |b| hex(&b))
    };
    let read_tags = [
        RICOH_IMAGE_CONTROL,
        RICOH_IMAGE_CONTROL_PARAMS,
        RICOH_COLOR_INFO,
        RICOH_HIGHLIGHT_CORRECTION,
        RICOH_SHADOW_CORRECTION,
        RICOH_LENS_CORR,
    ];
    for (i, tag) in read_tags.into_iter().chain(RICOH_DEBUG_ALSO).enumerate() {
        if i == read_tags.len() {
            read.push_str(" also");
        }
        match find(&ifd, tag) {
            Some(f) => read.push_str(&format!(
                " {tag:04x} t{} n{} {}",
                f.typ,
                f.count,
                value(&mut nt, &f, 64)
            )),
            None => read.push_str(&format!(" {tag:04x} absent")),
        }
    }
    let mut all = String::from("style tags   ");
    for f in &ifd {
        all.push_str(&format!(
            " {:04x}:{}:{}={}",
            f.tag,
            f.typ,
            f.count,
            value(&mut nt, f, 16)
        ));
    }
    Ok(vec![read, all])
}

#[cfg(test)]
mod tests;
