//! Fujifilm's film simulation and the settings on top of it, from the
//! JPEG a RAF embeds, and the stops its Dynamic Range exposed it
//! under.
//!
//! The tag numbers, array indexes, and the names of their values
//! follow exiv2's `src/fujimn_int.cpp` at
//! <https://github.com/Exiv2/exiv2>, GPL-2.0-or-later, copyright the
//! Exiv2 authors. The grain size and the scale of the white balance
//! shift follow ExifTool's `lib/Image/ExifTool/FujiFilm.pm`
//! (GrainEffectSize, WhiteBalanceFineTune), copyright Phil Harvey,
//! distributed under the same terms as Perl (the GPL or the Artistic
//! License).

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use ::rawler::bits::Endian;
use ::rawler::formats::tiff::{IFD, Value};

use super::camera_style::{Adaptive, AdaptiveValue, CameraStyle, Maker};
use super::jpeg::{jpeg_exif, jpeg_head};
use super::tiff::{TAG_EXIF_IFD, TAG_MAKER_NOTE, i32_at, int_first, note_error, read_up_to};
use crate::decode::rawler_backend::{RAF_MAGIC, be_u32_at, guarded, half_copy_at};
use crate::error::Result;

mod external;

pub use external::{
    ExternalJpegStyle, FujifilmRawRef, read_fujifilm_external_jpeg,
    read_fujifilm_external_jpeg_with_ref, read_fujifilm_raw_ref,
};

// Fujifilm. The maker note sits in the EXIF of the JPEG the RAF embeds;
// its IFD is little-endian with offsets from the note's own start. Tag
// numbers and values are exiv2's (its Fujifilm group), checked against
// exiv2's output on GFX 100S II files.

const FUJI_WHITE_BALANCE: u16 = 0x1002;
const FUJI_COLOR: u16 = 0x1003;
const FUJI_COLOR_TEMPERATURE: u16 = 0x1005;
const FUJI_WHITE_BALANCE_SHIFT: u16 = 0x100a;
const FUJI_SHADOW_TONE: u16 = 0x1040;
const FUJI_HIGHLIGHT_TONE: u16 = 0x1041;
const FUJI_GRAIN_ROUGHNESS: u16 = 0x1047;
const FUJI_COLOR_CHROME_EFFECT: u16 = 0x1048;
const FUJI_GRAIN_SIZE: u16 = 0x104c;
const FUJI_COLOR_CHROME_FX_BLUE: u16 = 0x104e;
const FUJI_FILM_MODE: u16 = 0x1401;
const FUJI_DYNAMIC_RANGE_SETTING: u16 = 0x1402;
const FUJI_DEVELOPMENT_DYNAMIC_RANGE: u16 = 0x1403;
const FUJI_AUTO_DYNAMIC_RANGE: u16 = 0x140b;
const FUJI_D_RANGE_PRIORITY: u16 = 0x1443;
const FUJI_D_RANGE_PRIORITY_FIXED: u16 = 0x1444;
const FUJI_D_RANGE_PRIORITY_AUTO: u16 = 0x1445;

const TAG_DATE_TIME_ORIGINAL: u16 = 0x9003;

/// A FilmMode code by the film's name, after exiv2's table.
fn fujifilm_film_name(code: i64) -> Option<&'static str> {
    Some(match code {
        0x000 => "Provia",
        0x100 => "Studio Portrait",
        0x110 => "Studio Portrait Enhanced Saturation",
        0x120 => "Astia",
        0x130 => "Studio Portrait Increased Sharpness",
        0x200 => "Velvia",
        0x300 => "Studio Portrait Ex",
        0x400 => "Velvia (F4)",
        0x500 => "Pro Neg. Std",
        0x501 => "Pro Neg. Hi",
        0x600 => "Classic Chrome",
        0x700 => "Eterna",
        0x800 => "Classic Neg.",
        0x900 => "Eterna Bleach Bypass",
        0xa00 => "Nostalgic Neg.",
        0xb00 => "Reala Ace",
        _ => return None,
    })
}

/// The monochrome simulations, which the Color tag names in place of a
/// FilmMode, after exiv2's table.
fn fujifilm_mono_name(code: i64) -> Option<&'static str> {
    Some(match code {
        0x300 => "Monochrome",
        0x301 => "Monochrome + R Filter",
        0x302 => "Monochrome + Ye Filter",
        0x303 => "Monochrome + G Filter",
        0x310 => "Sepia",
        0x500 => "Acros",
        0x501 => "Acros + R Filter",
        0x502 => "Acros + Ye Filter",
        0x503 => "Acros + G Filter",
        _ => return None,
    })
}

pub(super) fn fujifilm_raf(mut file: impl Read + Seek) -> Result<CameraStyle> {
    let mut header = [0u8; 92];
    file.read_exact(&mut header)?;
    let model = header[RAF_MODEL].split(|&b| b == 0).next().unwrap_or(&[]);
    let shift_in_look = !FUJI_SHIFT_IN_RAW.iter().any(|m| m.as_bytes() == model);
    let offset = be_u32_at(&header, 84);
    let len = be_u32_at(&header, 88);
    fujifilm_from_jpeg(&jpeg_head(&mut file, offset, len)?, shift_in_look)
}

/// The body's name in a RAF's header, NUL-padded.
const RAF_MODEL: std::ops::Range<usize> = 28..60;

/// The bodies measured to carry the white balance shift in the raw's
/// as-shot gains (`WB_GRBLevels`), by the name in the RAF's header: on
/// these the default develop has the shift already, and it is no
/// setting of the look. On every other body the shift counts (issue
/// 944): a GFX 50R's gains are the same at every shift, and equal
/// `WB_GRBLevelsAuto` on a shifted Auto frame, while its JPEG has the
/// shift (3,160 frames), and the gains users posted for an X-T1 and an
/// X-T20 say the same (pixls 17137). A body nobody has measured so gets
/// at most a few groups more than it needs, and never two looks in one.
/// A body goes on the list when its gains are seen to move with the
/// shift: the X-H2 (§879), and the GFX100RF, whose 118 shifted frames
/// all hold gains off the unshifted ones the RAF keeps beside them.
const FUJI_SHIFT_IN_RAW: [&str; 2] = ["X-H2", "GFX100RF"];

/// The head of the JPEG a RAF embeds, as [`jpeg_head`] reads it.
pub(super) fn raf_jpeg_head(mut file: impl Read + Seek) -> Result<Vec<u8>> {
    let mut header = [0u8; 92];
    file.read_exact(&mut header)?;
    let offset = be_u32_at(&header, 84);
    let len = be_u32_at(&header, 88);
    Ok(jpeg_head(&mut file, offset, len)?)
}

/// The stops a raw was exposed under the brightness its camera's own
/// rendering is meant at, by a dynamic-range setting whose amount the
/// file states: a Fujifilm frame's DR200 one stop, DR400 two, DR100
/// none (`Some(0.0)`). `None` for a file that is not a RAF, and for a
/// RAF that does not say by how much (no maker note, a setting or a
/// value the reader cannot name). Read from the RAF's head alone: its
/// header and its JPEG's EXIF.
pub fn exposure_lift_stream(mut file: impl Read + Seek) -> Result<Option<f32>> {
    exposure_lift_unguarded(&mut file)
}

/// [`exposure_lift_stream`] of the file at `path`, reading its head
/// alone, and only a RAF's: any other file is not opened. A RAF whose
/// head will not read says so in the log and has no lift.
pub fn exposure_lift_path(path: &Path) -> Option<f32> {
    let raf = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("raf"));
    if !raf {
        return None;
    }
    #[cfg(any(test, feature = "testing"))]
    LIFT_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(path.to_path_buf());
    let read = guarded(
        || half_copy_at(path),
        || exposure_lift_unguarded(&mut BufReader::new(File::open(path)?)),
    );
    read.unwrap_or_else(|e| {
        log::debug!("{}: the dynamic range's lift: {e}", path.display());
        None
    })
}

/// The RAF heads [`exposure_lift_path`] opened, on any thread, for the
/// tests that say a path reads none ([`lift_heads_read_under`]).
#[cfg(any(test, feature = "testing"))]
pub static LIFT_HEAD_READS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// How many RAF heads under `dir` [`exposure_lift_path`] has opened: a
/// test's own folder, whatever other tests read meanwhile.
#[cfg(any(test, feature = "testing"))]
pub fn lift_heads_read_under(dir: &Path) -> usize {
    LIFT_HEAD_READS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| p.starts_with(dir))
        .count()
}

fn exposure_lift_unguarded(mut file: impl Read + Seek) -> Result<Option<f32>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    if !head[..n].starts_with(RAF_MAGIC) {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let jpeg = raf_jpeg_head(file)?;
    Ok(fujifilm_note(&jpeg, fujifilm_lift_of_note)?.flatten())
}

/// The settings from the head of a Fujifilm camera JPEG.
fn fujifilm_from_jpeg(jpeg: &[u8], shift_in_look: bool) -> Result<CameraStyle> {
    Ok(
        fujifilm_note(jpeg, |note| fujifilm_from_note(note, shift_in_look))?
            .unwrap_or_else(|| CameraStyle::bare(Maker::Fujifilm)),
    )
}

/// `read` of the maker note in the head of a Fujifilm camera JPEG;
/// `None` for a head with no EXIF or no note in it.
fn fujifilm_note<T>(jpeg: &[u8], read: impl FnOnce(&[u8]) -> Result<T>) -> Result<Option<T>> {
    let Some(tiff) = jpeg_exif(jpeg) else {
        return Ok(None);
    };
    let root = IFD::new_root(&mut Cursor::new(tiff), 0).map_err(note_error)?;
    let note = root
        .get_sub_ifd(TAG_EXIF_IFD)
        .and_then(|exif| exif.get_entry(TAG_MAKER_NOTE))
        .and_then(|e| match &e.value {
            Value::Undefined(data) => Some(data.as_slice()),
            _ => None,
        });
    note.map(read).transpose()
}

/// A Fujifilm maker note's IFD, `FUJIFILM` header and all; `None` for
/// a note without the header.
fn fujifilm_note_ifd(note: &[u8]) -> Result<Option<IFD>> {
    if note.len() < 12 || !note.starts_with(b"FUJIFILM") {
        return Ok(None);
    }
    let start = u32::from_le_bytes(note[8..12].try_into().unwrap());
    IFD::new(&mut Cursor::new(note), start, 0, 0, Endian::Little, &[])
        .map(Some)
        .map_err(note_error)
}

/// [`exposure_lift_stream`] of a Fujifilm maker note.
fn fujifilm_lift_of_note(note: &[u8]) -> Result<Option<f32>> {
    let Some(ifd) = fujifilm_note_ifd(note)? else {
        return Ok(None);
    };
    Ok(fujifilm_lift(|tag| {
        ifd.get_entry(tag).and_then(|e| int_first(&e.value))
    }))
}

/// D-Range Priority level when `FUJI_D_RANGE_PRIORITY` (`0x1443`) is
/// present: `0` (Auto) reads `0x1445` (`DRangePriorityAuto`), `1`
/// (Fixed) reads `0x1444` (`DRangePriorityFixed`), each giving `1`
/// (Weak, +1 stop) or `2` (Strong, +2 stops). `None` when `0x1443` is
/// absent, and when it, or the level tag it points at, holds a value
/// we do not know: we log that and the caller reads the plain Dynamic
/// Range tags, as it did before this reader.
fn fujifilm_dr_priority(get: impl Fn(u16) -> Option<i64>) -> Option<(&'static str, f32)> {
    let drp = get(FUJI_D_RANGE_PRIORITY)?;
    let level = match drp {
        0 => get(FUJI_D_RANGE_PRIORITY_AUTO),
        1 => get(FUJI_D_RANGE_PRIORITY_FIXED),
        _ => None,
    };
    match level {
        Some(1) => Some(("Weak", 1.0)),
        Some(2) => Some(("Strong", 2.0)),
        _ => {
            log::debug!(
                "fujifilm: D-Range Priority {drp} with level {level:?} is not known; \
                 reading the Dynamic Range tags"
            );
            None
        }
    }
}

/// The stops a Fujifilm body exposed its raw under its rendering for
/// its Dynamic Range or D-Range Priority setting. At DR200 / D-Range
/// Priority Weak and DR400 / D-Range Priority Strong the camera meters
/// as at DR100, exposes the raw one or two stops under to keep that
/// much more highlight, and lifts the rest back in its own rendering.
/// Which tag says the amount depends on the setting (exiv2's Fujifilm
/// tags, verified on X-H2, X-Pro2, and X-Pro1 RAFs):
/// `DRangePriority` (`0x1443`) wins when present (`0` Auto reads
/// `0x1445`, `1` Fixed reads `0x1444`: `1` Weak = +1 stop, `2` Strong
/// = +2 stops; the camera omits `0x1402`/`0x1403`/`0x140b` here).
/// Otherwise, `DynamicRangeSetting` Manual (`1`), or none on a body
/// that writes only the result, is `DevelopmentDynamicRange` (`0x1403`);
/// Auto (`0`) is what the camera chose, `AutoDynamicRange` (`0x140b`);
/// Standard (`256`) is DR100. The wide modes (`512` and `513`), the
/// film simulation mode (`32768`), or any unrecognized value give `None`.
fn fujifilm_lift(get: impl Fn(u16) -> Option<i64>) -> Option<f32> {
    if let Some((_, stops)) = fujifilm_dr_priority(&get) {
        return Some(stops);
    }
    let percent = match get(FUJI_DYNAMIC_RANGE_SETTING) {
        Some(1) | None => get(FUJI_DEVELOPMENT_DYNAMIC_RANGE)?,
        Some(0) => get(FUJI_AUTO_DYNAMIC_RANGE)?,
        Some(256) => 100,
        _ => return None,
    };
    match percent {
        100 => Some(0.0),
        200 => Some(1.0),
        400 => Some(2.0),
        _ => None,
    }
}

/// Fujifilm `Color` (`0x1003`) saturation label on a color simulation
/// (after exiv2's table); `None` for `0` (normal) or an unrecognized code.
fn fujifilm_color_label(code: i64) -> Option<&'static str> {
    Some(match code {
        0x0080 => "+1",
        0x0100 => "+2",
        0x00c0 => "+3",
        0x00e0 => "+4",
        0x0180 => "-1",
        0x0400 => "-2",
        0x04c0 => "-3",
        0x04e0 => "-4",
        _ => return None,
    })
}

/// Fujifilm `ColorChromeEffect` (`0x1048`) / `ColorChromeFXBlue` (`0x104e`)
/// level label; `None` for `0` (Off) or an unrecognized code.
fn fujifilm_chrome_label(code: i64) -> Option<&'static str> {
    Some(match code {
        32 => "Weak",
        64 => "Strong",
        _ => return None,
    })
}

/// Fujifilm signed `HighlightTone` (`0x1041`) / `ShadowTone` (`0x1040`)
/// label (steps of 8 = 0.5, negated: `-16` is `+1`, `8` is `-0.5`);
/// `None` for `0` or an out-of-range / non-half-step value.
fn fujifilm_tone_label(raw: i64) -> Option<String> {
    if raw == 0 || raw % 8 != 0 || raw.abs() > 64 {
        return None;
    }
    let halves = -raw / 8;
    if halves % 2 == 0 {
        Some(format!("{:+}", halves / 2))
    } else {
        let sign = if halves > 0 { '+' } else { '-' };
        Some(format!("{sign}{}.5", halves.abs() / 2))
    }
}

/// `WhiteBalanceFineTune` counts 20 to a step of the camera's menu.
const FUJI_WB_STEP: i64 = 20;

/// The settings moved off neutral on top of a simulation, in the order
/// a recipe names them: `None` for one whose value is not known.
fn fujifilm_tweaks(
    is_color_sim: bool,
    color: Option<i64>,
    chrome: Option<i64>,
    chrome_blue: Option<i64>,
    highlight: Option<i64>,
    shadow: Option<i64>,
) -> Vec<Option<String>> {
    let moved = |v: Option<i64>| v.filter(|&v| v != 0);
    let named = |name: &str, label: Option<String>| label.map(|l| format!("{name} {l}"));
    let chrome_label = |v| fujifilm_chrome_label(v).map(str::to_string);
    [
        moved(color)
            .filter(|_| is_color_sim)
            .map(|v| named("Color", fujifilm_color_label(v).map(str::to_string))),
        moved(chrome).map(|v| named("Chrome", chrome_label(v))),
        moved(chrome_blue).map(|v| named("Chrome Blue", chrome_label(v))),
        moved(highlight).map(|v| named("Highlight", fujifilm_tone_label(v))),
        moved(shadow).map(|v| named("Shadow", fujifilm_tone_label(v))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Canonical Fujifilm recipe suffix for a DR100, DR200, or DR400 frame
/// with deterministic non-neutral tweaks ([`fujifilm_tweaks`]), a white
/// balance shift that is of the look (`wb_shift`, red then blue in
/// steps) after them, said as Info says it ([`fujifilm_shift_label`]);
/// `None` when neutral or any nonzero value is unknown.
fn fujifilm_recipe(tweaks: &[Option<String>], wb_shift: (i32, i32)) -> Option<String> {
    let mut parts: Vec<String> = tweaks.iter().cloned().collect::<Option<_>>()?;
    let (red, blue) = (i64::from(wb_shift.0), i64::from(wb_shift.1));
    if let Some(shift) = fujifilm_shift_label(red * FUJI_WB_STEP, blue * FUJI_WB_STEP) {
        parts.push(format!("WB {shift}"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The dynamic range above 100% the camera applied, "DR400", chosen by
/// hand or by its Auto; `None` at 100% or for a value not known.
fn fujifilm_dr_label(get: impl Fn(u16) -> Option<i64>) -> Option<&'static str> {
    let applied = match get(FUJI_DYNAMIC_RANGE_SETTING) {
        Some(0) => get(FUJI_AUTO_DYNAMIC_RANGE),
        Some(1) | None => get(FUJI_DEVELOPMENT_DYNAMIC_RANGE),
        Some(512) => Some(230),
        Some(513) => Some(400),
        _ => None,
    };
    match applied {
        Some(200) => Some("DR200"),
        Some(230) => Some("DR230"),
        Some(400) => Some("DR400"),
        _ => None,
    }
}

/// Fujifilm `GrainEffectRoughness` (`0x1047`) and `GrainEffectSize`
/// (`0x104c`, absent on older bodies): "Weak Small", "Strong"; `None`
/// for off or a roughness not known.
fn fujifilm_grain_label(roughness: Option<i64>, size: Option<i64>) -> Option<String> {
    let roughness = fujifilm_chrome_label(roughness?)?;
    Some(match size {
        Some(16) => format!("{roughness} Small"),
        Some(32) => format!("{roughness} Large"),
        _ => roughness.to_string(),
    })
}

/// Fujifilm `WhiteBalanceFineTune` (`0x100a`), red then blue, in steps
/// of the camera's own menu, which the file keeps times 20: "R+2 B-5",
/// a side at 0 left out. `None` for no shift, and for a value that is
/// not whole steps within the menu's 9 either way.
fn fujifilm_shift_label(red: i64, blue: i64) -> Option<String> {
    let parts: Vec<String> = [
        ("R", fujifilm_shift_step(red)?),
        ("B", fujifilm_shift_step(blue)?),
    ]
    .into_iter()
    .filter(|&(_, v)| v != 0)
    .map(|(side, v)| format!("{side}{v:+}"))
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// One side of `WhiteBalanceFineTune` in steps of the camera's menu,
/// which runs to nine either way; `None` for a value that is no step.
fn fujifilm_shift_step(raw: i64) -> Option<i64> {
    (raw % FUJI_WB_STEP == 0 && raw.abs() <= 9 * FUJI_WB_STEP).then_some(raw / FUJI_WB_STEP)
}

/// The settings in a Fujifilm maker note, `FUJIFILM` header and all.
/// `shift_in_look` is for every body but those of [`FUJI_SHIFT_IN_RAW`]:
/// there the white balance shift is a setting of the look.
fn fujifilm_from_note(note: &[u8], shift_in_look: bool) -> Result<CameraStyle> {
    let mut style = CameraStyle::bare(Maker::Fujifilm);
    let Some(ifd) = fujifilm_note_ifd(note)? else {
        return Ok(style);
    };
    let get = |tag: u16| ifd.get_entry(tag).and_then(|e| int_first(&e.value));

    let is_color_sim = get(FUJI_FILM_MODE).is_some();
    if let Some(code) = get(FUJI_FILM_MODE) {
        match fujifilm_film_name(code) {
            Some(name) => {
                style.style = Some(name.to_string());
                style.style_fixed = true;
            }
            None => style.style = Some(format!("Unknown ({code})")),
        }
    } else if let Some(name) = get(FUJI_COLOR).and_then(fujifilm_mono_name) {
        style.style = Some(name.to_string());
        style.style_fixed = true;
    }

    // D-Range Priority (0x1443) wins when present: the camera omits
    // DynamicRangeSetting (0x1402), DevelopmentDynamicRange (0x1403),
    // and AutoDynamicRange (0x140b), forces Highlight/Shadow Tone to 0,
    // and applies its own curve on top of the simulation. Each known
    // level (Weak or Strong) gets a group of its own rather than mixing
    // into the plain film simulation's group. A value we do not know
    // falls back to the Dynamic Range tags, as before.
    const DR: &str = "Dynamic Range";
    const DRP: &str = "D-Range Priority";
    let mut dr_is_recipe = false;
    if let Some((level, _)) = fujifilm_dr_priority(get) {
        if style.style_fixed
            && let Some(name) = style.style.take()
        {
            style.style = Some(format!("{name} D-Range Priority {level}"));
        }
        style.adaptive.push(Adaptive::known(DRP, false));
    } else {
        // DynamicRangeSetting: 0 Auto (AutoDynamicRange then says what
        // the camera chose: 100, 200 or 400), 1 Manual
        // (DevelopmentDynamicRange says 100, 200 or 400), 256 Standard
        // (100%), 512 Wide mode 1 (230%), 513 Wide mode 2 (400%), 32768
        // Film simulation mode. Anything above 100 lifts the shadows;
        // Auto that picked 100% applied no DR expansion and renders like
        // Manual DR100.
        let setting = get(FUJI_DYNAMIC_RANGE_SETTING);
        let development = get(FUJI_DEVELOPMENT_DYNAMIC_RANGE);
        let auto = get(FUJI_AUTO_DYNAMIC_RANGE);
        let dr = match (setting, development, auto) {
            (Some(0), _, Some(100)) => Adaptive::known(DR, false),
            (Some(0), _, _) => Adaptive::known(DR, true),
            (Some(1) | None, Some(100), _) => Adaptive::known(DR, false),
            (Some(1) | None, Some(200 | 400), _) => Adaptive::known(DR, true),
            (Some(256), _, _) => Adaptive::known(DR, false),
            (Some(512 | 513), _, _) => Adaptive::known(DR, true),
            _ => Adaptive::unknown(DR),
        };
        let drp = match get(FUJI_D_RANGE_PRIORITY) {
            None => Adaptive::known(DRP, false),
            Some(0 | 1) => Adaptive::known(DRP, true),
            Some(_) => Adaptive::unknown(DRP),
        };
        dr_is_recipe = !drp.on
            && (!dr.on
                || matches!(
                    (setting, development, auto),
                    (Some(0), _, Some(200 | 400)) | (Some(1) | None, Some(200 | 400), _)
                ));
        style.adaptive.push(dr);
        style.adaptive.push(drp);
    }

    // Signed, in steps of 16 (or 8 on half-step bodies); nonzero is a
    // tone tweak on top of the simulation.
    let tone = |tag| {
        ifd.get_entry(tag)
            .and_then(|e| i32_at(&e.value, 0))
            .filter(|&v| v != 0)
    };
    let hl = tone(FUJI_HIGHLIGHT_TONE);
    let sh = tone(FUJI_SHADOW_TONE);
    if hl.is_some() {
        style.adaptive.push(Adaptive::known("Highlight Tone", true));
    }
    if sh.is_some() {
        style.adaptive.push(Adaptive::known("Shadow Tone", true));
    }

    // Color (0x1003) names the monochrome simulation when FilmMode is
    // absent, and saturation (0 normal, nonzero tweaked) when FilmMode
    // is present. Color Chrome Effect (0x1048) and Color Chrome FX Blue
    // (0x104e) are 0 Off, 32 Weak, 64 Strong (absent on older bodies);
    // any nonzero value alters the simulation's colors.
    let color = get(FUJI_COLOR);
    let chrome = get(FUJI_COLOR_CHROME_EFFECT);
    let chrome_blue = get(FUJI_COLOR_CHROME_FX_BLUE);
    if is_color_sim && color.is_some_and(|v| v != 0) {
        style.adaptive.push(Adaptive::known("Color", true));
    }
    if chrome.is_some_and(|v| v != 0) {
        style
            .adaptive
            .push(Adaptive::known("Color Chrome Effect", true));
    }
    if chrome_blue.is_some_and(|v| v != 0) {
        style
            .adaptive
            .push(Adaptive::known("Color Chrome FX Blue", true));
    }

    let tweaks = fujifilm_tweaks(is_color_sim, color, chrome, chrome_blue, hl, sh);

    // The white balance shift (0x100a): red then blue, 20 to a step of
    // the camera's menu. The camera renders its JPEG with the shift.
    // Unless the body is one measured to carry it in the raw's as-shot
    // gains, it is a setting of the look: the frame is not fixed, and a
    // recipe is named with it. A value that is no whole step is not
    // known. On a measured body the raw carries the shift, and it is
    // not read.
    let wb_shift = match ifd.get_entry(FUJI_WHITE_BALANCE_SHIFT) {
        Some(e) if shift_in_look => (|| {
            let red = fujifilm_shift_step(i32_at(&e.value, 0)?)?;
            let blue = fujifilm_shift_step(i32_at(&e.value, 1)?)?;
            Some((red as i32, blue as i32))
        })(),
        _ => Some((0, 0)),
    };
    match wb_shift {
        Some((r, b)) => {
            for (name, steps) in [
                ("White Balance Shift Red", r),
                ("White Balance Shift Blue", b),
            ] {
                if steps != 0 {
                    let step = AdaptiveValue::Step(steps);
                    style.adaptive.push(Adaptive::set(name, step));
                }
            }
        }
        None => style
            .adaptive
            .push(Adaptive::unknown("White Balance Shift")),
    }

    if dr_is_recipe
        && style.group_key().is_some()
        && let Some(wb_shift) = wb_shift
    {
        style.recipe = fujifilm_recipe(&tweaks, wb_shift);
    }

    let dr = fujifilm_dr_priority(get)
        .is_none()
        .then(|| fujifilm_dr_label(get))
        .flatten();
    let grain = fujifilm_grain_label(get(FUJI_GRAIN_ROUGHNESS), get(FUJI_GRAIN_SIZE));
    let shift = ifd
        .get_entry(FUJI_WHITE_BALANCE_SHIFT)
        .and_then(|e| fujifilm_shift_label(i32_at(&e.value, 0)?, i32_at(&e.value, 1)?));
    let settings: Vec<String> = dr
        .map(str::to_string)
        .into_iter()
        .chain(tweaks.into_iter().flatten())
        .chain(grain.map(|g| format!("Grain {g}")))
        .chain(shift.map(|s| format!("WB {s}")))
        .collect();
    style.settings = (!settings.is_empty()).then(|| settings.join(", "));

    Ok(style)
}

#[cfg(test)]
mod tests;
