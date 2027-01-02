//! A Fujifilm JPEG beside its RAF (an X RAW Studio export), checked
//! against the JPEG the RAF embeds.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use ::rawler::formats::tiff::{IFD, Value};

use super::super::camera_style::{CameraStyle, Maker};
use super::super::identity::TAG_SOFTWARE;
use super::super::jpeg::JPEG_HEAD;
use super::super::tiff::{
    TAG_COLOR_SPACE, TAG_EXIF_IFD, TAG_MAKE, TAG_MAKER_NOTE, TAG_MODEL, TAG_ORIENTATION, i32_at,
    int_first, note_error, read_up_to,
};
use super::{
    FUJI_COLOR_TEMPERATURE, FUJI_SHIFT_IN_RAW, FUJI_WHITE_BALANCE, FUJI_WHITE_BALANCE_SHIFT,
    RAF_MODEL, TAG_DATE_TIME_ORIGINAL, fujifilm_from_note, fujifilm_lift_of_note,
    fujifilm_note_ifd, fujifilm_shift_step,
};
use crate::decode::focus::{RAF_HEAD, raf_cropped_size};
use crate::decode::rawler_backend::{RAF_MAGIC, be_u32_at, guarded, half_copy_at};
use crate::error::Result;

/// The rendering settings and capture lift of an external Fujifilm
/// JPEG (such as an X RAW Studio export) validated against its paired
/// `.RAF` file's embedded JPEG.
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalJpegStyle {
    pub style: CameraStyle,
    /// Capture lift from the external JPEG's own maker notes (`0.0` for
    /// DR100, `1.0` for DR200 / D-Range Priority Weak, `2.0` for DR400
    /// / D-Range Priority Strong), so lowered-DR exports (e.g. a DR200
    /// raw exported at DR100) match the target JPEG's highlight shoulder.
    pub lift: Option<f32>,
}

/// EXIF, ICC color-space check, and pixel dimensions scanned from a
/// JPEG's marker headers without decoding scan data.
#[derive(Debug, Clone, Default)]
struct JpegMeta {
    /// Raw TIFF bytes inside `APP1 Exif\0\0`.
    exif: Option<Vec<u8>>,
    /// True when an `APP2 ICC_PROFILE` chunk names a non-sRGB space
    /// (Adobe RGB, Display P3, ProPhoto / ROMM).
    non_srgb_icc: bool,
    /// Pixel `(width, height)` from the first SOF marker.
    dims: Option<(u32, u32)>,
}

fn is_sof_marker(marker: u8) -> bool {
    matches!(
        marker,
        0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
    )
}

fn scan_marker_body(marker: u8, body: &[u8], meta: &mut JpegMeta) {
    if marker == 0xe1
        && meta.exif.is_none()
        && (6..=JPEG_HEAD as usize).contains(&body.len())
        && body.starts_with(b"Exif\0\0")
    {
        meta.exif = Some(body[6..].to_vec());
    } else if marker == 0xe2
        && !meta.non_srgb_icc
        && body.len() >= 14
        && body.starts_with(b"ICC_PROFILE\0")
    {
        let take = body.len().min(4096);
        // Strip NUL bytes so both ICC v2 ASCII and ICC v4 UTF-16BE
        // `mluc` descriptions (such as Apple Display P3) match.
        let lower: Vec<u8> = body[14..take]
            .iter()
            .filter(|&&b| b != 0)
            .map(u8::to_ascii_lowercase)
            .collect();
        for needle in [
            &b"adobe rgb"[..],
            &b"display p3"[..],
            &b"prophoto"[..],
            &b"romm"[..],
        ] {
            if lower.windows(needle.len()).any(|w| w == needle) {
                meta.non_srgb_icc = true;
                break;
            }
        }
    } else if is_sof_marker(marker) && meta.dims.is_none() && body.len() >= 5 {
        let h = u16::from_be_bytes([body[1], body[2]]) as u32;
        let w = u16::from_be_bytes([body[3], body[4]]) as u32;
        if w > 0 && h > 0 {
            meta.dims = Some((w, h));
        }
    }
}

/// Scan JPEG markers in `[at, at + len)` for EXIF, non-sRGB ICC, and
/// SOF dimensions. Reads up to [`JPEG_HEAD`] in a single read so
/// typical camera/X RAW Studio JPEGs incur one read syscall and zero
/// per-marker seeks, falling back to seeking only if markers extend
/// past [`JPEG_HEAD`].
fn jpeg_scan_meta(file: &mut (impl Read + Seek), at: u64, len: u64) -> std::io::Result<JpegMeta> {
    let mut meta = JpegMeta::default();
    let end = at.saturating_add(len);
    let head_len = len.min(JPEG_HEAD) as usize;
    if head_len < 2 {
        return Ok(meta);
    }
    file.seek(SeekFrom::Start(at))?;
    let mut buf = vec![0u8; head_len];
    let n = read_up_to(file, &mut buf)?;
    buf.truncate(n);
    if buf.len() < 2 || buf[..2] != [0xff, 0xd8] {
        return Ok(meta);
    }

    // Fast path: scan segments inside the buffered prefix.
    let mut rel = 2usize;
    let mut hit_end_marker = false;
    while rel + 4 <= buf.len() {
        if buf[rel] != 0xff {
            hit_end_marker = true;
            break;
        }
        let marker = buf[rel + 1];
        if marker == 0xda || marker == 0xd9 {
            hit_end_marker = true;
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            rel += 2;
            continue;
        }
        let seg_len = u16::from_be_bytes([buf[rel + 2], buf[rel + 3]]) as usize;
        if seg_len < 2 || at + (rel + 2 + seg_len) as u64 > end {
            hit_end_marker = true;
            break;
        }
        if rel + 2 + seg_len > buf.len() {
            // Segment extends past the buffered head; continue with seek loop.
            break;
        }
        scan_marker_body(marker, &buf[rel + 4..rel + 2 + seg_len], &mut meta);
        rel += 2 + seg_len;
        if meta.exif.is_some() && meta.dims.is_some() && meta.non_srgb_icc {
            return Ok(meta);
        }
    }
    if hit_end_marker || at + (rel as u64) + 4 > end {
        return Ok(meta);
    }

    // Fallback: seek past segments that extend beyond `JPEG_HEAD`.
    let mut pos = at + rel as u64;
    while pos + 4 <= end {
        file.seek(SeekFrom::Start(pos))?;
        let mut hdr = [0u8; 4];
        if file.read_exact(&mut hdr).is_err() || hdr[0] != 0xff {
            break;
        }
        let marker = hdr[1];
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            pos += 2;
            continue;
        }
        let seg_len = u16::from_be_bytes([hdr[2], hdr[3]]) as u64;
        if seg_len < 2 || pos + 2 + seg_len > end {
            break;
        }
        let body_len = seg_len - 2;
        if marker == 0xe1 && meta.exif.is_none() && (6..=JPEG_HEAD).contains(&body_len) {
            let mut body = vec![0u8; body_len as usize];
            if file.read_exact(&mut body).is_ok() {
                scan_marker_body(marker, &body, &mut meta);
            }
        } else if marker == 0xe2 && !meta.non_srgb_icc && body_len >= 14 {
            let mut body = vec![0u8; body_len.min(4096) as usize];
            if file.read_exact(&mut body).is_ok() {
                scan_marker_body(marker, &body, &mut meta);
            }
        } else if is_sof_marker(marker) && meta.dims.is_none() && body_len >= 5 {
            let mut sof = [0u8; 5];
            if file.read_exact(&mut sof).is_ok() {
                scan_marker_body(marker, &sof, &mut meta);
            }
        }
        pos += 2 + seg_len;
        if meta.exif.is_some() && meta.dims.is_some() && meta.non_srgb_icc {
            break;
        }
    }
    Ok(meta)
}

/// Whether `software` is what a Fujifilm body signs its JPEGs with:
/// "Digital Camera", the model as EXIF names it, and the firmware's
/// version ("Digital Camera X-T4 Ver2.12"). The same on the X-T2, X-T3,
/// X-T4, X-T5, X-E4, X100VI, and GFX100S II, and X RAW Studio, which has
/// the camera make the JPEG, leaves the camera's. An editor writes its
/// own name there, so no list of editors is needed.
fn is_camera_software(software: &str, model: &str) -> bool {
    software
        .strip_prefix("Digital Camera ")
        .and_then(|s| s.strip_prefix(model))
        .is_some_and(|s| s.starts_with(" Ver"))
}

fn ifd_ascii(ifd: &IFD, tag: u16) -> Option<String> {
    let s = match &ifd.get_entry(tag)?.value {
        Value::Ascii(v) => v.strings().first()?.trim().to_string(),
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// The smallest external JPEG taken, as a share of the embedded JPEG's
/// pixels: a quarter, half its size each way. The camera's smallest
/// size is half of them (an X-T4's S, 3120 by 2080, against 4416 by
/// 2944) or more.
const EXTERNAL_LEAST: u64 = 4;

fn pixels((w, h): (u32, u32)) -> u64 {
    u64::from(w) * u64::from(h)
}

fn oriented_dims(dims: (u32, u32), orientation: u16) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (dims.1, dims.0)
    } else {
        dims
    }
}

fn fujifilm_note_shift(ifd: &IFD) -> Option<(i32, i32)> {
    let Some(e) = ifd.get_entry(FUJI_WHITE_BALANCE_SHIFT) else {
        return Some((0, 0));
    };
    let r = fujifilm_shift_step(i32_at(&e.value, 0)?)?;
    let b = fujifilm_shift_step(i32_at(&e.value, 1)?)?;
    Some((r as i32, b as i32))
}

/// Parsed reference metadata from one `.RAF` file's embedded JPEG,
/// reused across all external JPEGs paired with that `.RAF` so the raw
/// is only opened and scanned once per survey.
#[derive(Debug, Clone)]
pub struct FujifilmRawRef {
    exif_model: String,
    date_time_original: String,
    oriented_dims: Option<(u32, u32)>,
    /// The raw's own pixels, cropped as the camera crops them; `None`
    /// where the RAF does not say.
    raw_pixels: Option<u64>,
    white_balance: Option<i64>,
    color_temperature: Option<i64>,
    raw_shift: (i32, i32),
    raw_shift_baked: bool,
}

fn note_bytes(exif: &IFD) -> Option<&[u8]> {
    match &exif.get_entry(TAG_MAKER_NOTE)?.value {
        Value::Undefined(data) => Some(data.as_slice()),
        _ => None,
    }
}

fn fujifilm_raw_ref_from_meta(
    raw_model: &str,
    raw_meta: &JpegMeta,
    raw_pixels: Option<u64>,
) -> Result<Option<FujifilmRawRef>> {
    let Some(raw_tiff) = &raw_meta.exif else {
        return Ok(None);
    };
    let raw_root = IFD::new_root(&mut Cursor::new(raw_tiff), 0).map_err(note_error)?;
    let Some(raw_exif) = raw_root.get_sub_ifd(TAG_EXIF_IFD) else {
        return Ok(None);
    };
    let Some(date_time_original) = ifd_ascii(raw_exif, TAG_DATE_TIME_ORIGINAL) else {
        return Ok(None);
    };
    let Some(raw_note) = note_bytes(raw_exif) else {
        return Ok(None);
    };
    let Some(raw_ifd) = fujifilm_note_ifd(raw_note)? else {
        return Ok(None);
    };
    let Some(raw_shift) = fujifilm_note_shift(&raw_ifd) else {
        return Ok(None);
    };
    let exif_model = ifd_ascii(&raw_root, TAG_MODEL).unwrap_or_default();
    let oriented_dims = raw_meta.dims.map(|rd| {
        let ro = raw_root
            .get_entry(TAG_ORIENTATION)
            .and_then(|e| int_first(&e.value))
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(1);
        oriented_dims(rd, ro)
    });
    let tag_int = |tag: u16| raw_ifd.get_entry(tag).and_then(|e| int_first(&e.value));
    Ok(Some(FujifilmRawRef {
        exif_model,
        date_time_original,
        oriented_dims,
        raw_pixels,
        white_balance: tag_int(FUJI_WHITE_BALANCE),
        color_temperature: tag_int(FUJI_COLOR_TEMPERATURE),
        raw_shift,
        raw_shift_baked: FUJI_SHIFT_IN_RAW
            .iter()
            .any(|m| m.eq_ignore_ascii_case(raw_model)),
    }))
}

/// Read the reference metadata from a Fujifilm `.RAF` file once, for
/// validating one or more sibling external JPEGs via
/// [`read_fujifilm_external_jpeg_with_ref`].
pub fn read_fujifilm_raw_ref(raw_path: &Path) -> Result<Option<FujifilmRawRef>> {
    guarded(
        || half_copy_at(raw_path),
        || {
            let mut rf = BufReader::new(File::open(raw_path)?);
            let mut header = [0u8; RAF_HEAD];
            if rf.read_exact(&mut header).is_err() || !header.starts_with(RAF_MAGIC) {
                return Ok(None);
            }
            let model_bytes = header[RAF_MODEL].split(|&b| b == 0).next().unwrap_or(&[]);
            let raw_model = std::str::from_utf8(model_bytes).unwrap_or("").trim();
            let offset = be_u32_at(&header, 84);
            let len = be_u32_at(&header, 88);
            let raw_meta = jpeg_scan_meta(&mut rf, offset, len)?;
            let raw_pixels = raf_cropped_size(&mut rf, &header)?.map(|(w, h)| (w * h) as u64);
            fujifilm_raw_ref_from_meta(raw_model, &raw_meta, raw_pixels)
        },
    )
}

/// Validate an external Fujifilm JPEG against a pre-parsed
/// [`FujifilmRawRef`] from its paired `.RAF` file.
pub fn read_fujifilm_external_jpeg_with_ref(
    raw_ref: &FujifilmRawRef,
    jpeg_path: &Path,
) -> Result<Option<ExternalJpegStyle>> {
    guarded(
        || half_copy_at(jpeg_path),
        || {
            let mut ef = BufReader::new(File::open(jpeg_path)?);
            let ext_len = ef.seek(SeekFrom::End(0))?;
            let ext_meta = jpeg_scan_meta(&mut ef, 0, ext_len)?;
            fujifilm_external_jpeg_from_ref_and_meta(raw_ref, &ext_meta)
        },
    )
}

/// Validate an external Fujifilm JPEG (such as an X RAW Studio export)
/// against its paired `.RAF` file's embedded JPEG and return its
/// [`CameraStyle`] and capture lift; `Ok(None)` when the JPEG is not a
/// matching, uncropped, sRGB, WB-compatible Fujifilm maker render.
pub fn read_fujifilm_external_jpeg(
    raw_path: &Path,
    jpeg_path: &Path,
) -> Result<Option<ExternalJpegStyle>> {
    let Some(raw_ref) = read_fujifilm_raw_ref(raw_path)? else {
        return Ok(None);
    };
    read_fujifilm_external_jpeg_with_ref(&raw_ref, jpeg_path)
}

#[cfg(test)]
fn fujifilm_external_jpeg_from_meta(
    raw_model: &str,
    raw_meta: &JpegMeta,
    ext_meta: &JpegMeta,
) -> Result<Option<ExternalJpegStyle>> {
    let raw_pixels = raw_meta.dims.map(pixels);
    let Some(raw_ref) = fujifilm_raw_ref_from_meta(raw_model, raw_meta, raw_pixels)? else {
        return Ok(None);
    };
    fujifilm_external_jpeg_from_ref_and_meta(&raw_ref, ext_meta)
}

fn fujifilm_external_jpeg_from_ref_and_meta(
    raw_ref: &FujifilmRawRef,
    ext_meta: &JpegMeta,
) -> Result<Option<ExternalJpegStyle>> {
    if ext_meta.non_srgb_icc {
        return Ok(None);
    }
    let Some(ext_tiff) = &ext_meta.exif else {
        return Ok(None);
    };
    let ext_root = IFD::new_root(&mut Cursor::new(ext_tiff), 0).map_err(note_error)?;

    // Provenance: Fujifilm make, matching model, and the camera's own
    // signature, which an editor replaces.
    let ext_make = ifd_ascii(&ext_root, TAG_MAKE).unwrap_or_default();
    if Maker::from_make(&ext_make) != Maker::Fujifilm {
        return Ok(None);
    }
    let ext_exif_model = ifd_ascii(&ext_root, TAG_MODEL).unwrap_or_default();
    if ext_exif_model.is_empty()
        || (!raw_ref.exif_model.is_empty()
            && !ext_exif_model.eq_ignore_ascii_case(&raw_ref.exif_model))
    {
        return Ok(None);
    }
    if !ifd_ascii(&ext_root, TAG_SOFTWARE).is_some_and(|s| is_camera_software(&s, &ext_exif_model))
    {
        return Ok(None);
    }

    let Some(ext_exif) = ext_root.get_sub_ifd(TAG_EXIF_IFD) else {
        return Ok(None);
    };

    // Matching DateTimeOriginal confirms both come from the same shot.
    let Some(ext_dt) = ifd_ascii(ext_exif, TAG_DATE_TIME_ORIGINAL) else {
        return Ok(None);
    };
    if raw_ref.date_time_original != ext_dt {
        return Ok(None);
    }

    // Require sRGB (1) or absent EXIF ColorSpace (reject 2/65535 AdobeRGB).
    if let Some(cs) = ext_exif
        .get_entry(TAG_COLOR_SPACE)
        .and_then(|e| int_first(&e.value))
        && cs != 1
    {
        return Ok(None);
    }

    let (Some((rw, rh)), Some(ed)) = (raw_ref.oriented_dims, ext_meta.dims) else {
        return Ok(None);
    };

    // Size: no more pixels than the raw has, and no fewer than a share
    // of the embedded JPEG's, which the match is made for.
    if raw_ref.raw_pixels.is_some_and(|most| pixels(ed) > most)
        || pixels(ed) < pixels((rw, rh)) / EXTERNAL_LEAST
    {
        return Ok(None);
    }

    // Geometry: oriented aspect ratio must match the embedded JPEG within 1%.
    let eo = ext_root
        .get_entry(TAG_ORIENTATION)
        .and_then(|e| int_first(&e.value))
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(1);
    let (ew, eh) = oriented_dims(ed, eo);
    let r_ratio = rw as f64 / rh as f64;
    let e_ratio = ew as f64 / eh as f64;
    if (e_ratio / r_ratio - 1.0).abs() > 0.01 {
        return Ok(None);
    }

    let Some(ext_note) = note_bytes(ext_exif) else {
        return Ok(None);
    };
    let Some(ext_ifd) = fujifilm_note_ifd(ext_note)? else {
        return Ok(None);
    };

    // Base white balance must match the raw's embedded JPEG so we do
    // not pair a different WB mode/Kelvin against the raw's as-shot gains.
    let tag_int = |tag: u16| ext_ifd.get_entry(tag).and_then(|e| int_first(&e.value));
    if raw_ref.white_balance != tag_int(FUJI_WHITE_BALANCE)
        || raw_ref.color_temperature != tag_int(FUJI_COLOR_TEMPERATURE)
    {
        return Ok(None);
    }

    // White balance shift (§1063): X RAW Studio never rewrites the raw's
    // WB_GRBLevels. On FUJI_SHIFT_IN_RAW bodies, if the raw itself was
    // shifted, only accept an external JPEG with the same shift (with
    // shift_in_look = false); if the raw was unshifted (or the body
    // leaves shift out of the raw), any external shift is of the look.
    let Some(ext_shift) = fujifilm_note_shift(&ext_ifd) else {
        return Ok(None);
    };
    let shift_in_look = if raw_ref.raw_shift_baked && raw_ref.raw_shift != (0, 0) {
        if ext_shift != raw_ref.raw_shift {
            return Ok(None);
        }
        false
    } else {
        true
    };

    let style = fujifilm_from_note(ext_note, shift_in_look)?;
    if style.group_key().is_none() {
        return Ok(None);
    }
    let lift = fujifilm_lift_of_note(ext_note)?;
    Ok(Some(ExternalJpegStyle { style, lift }))
}

#[cfg(test)]
mod tests;
