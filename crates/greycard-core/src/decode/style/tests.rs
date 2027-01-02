//! The files built in code that the tests of more than one reader share.

use std::io::Cursor;

use ::rawler::formats::tiff::GenericTiffReader;

use super::camera_style::{CameraStyle, read_stream};
use super::canon::{
    CANON_AUTO_LIGHTING_OPTIMIZER, CANON_HIGHLIGHT_TONE_PRIORITY, CANON_LIGHTING_OPT,
    CANON_PERIPHERAL_ILLUMINATION, CANON_PERIPHERAL_LIGHTING, CANON_PICTURE_STYLE,
    CANON_PICTURE_STYLE_USER_DEF, CANON_PROCESSING_INFO, CANON_VIGNETTING_CORR2, canon_from_note,
};
use super::leica::TYPE_BYTE;
use super::lens::{OLYMPUS_EQUIPMENT, OLYMPUS_LENS_MODEL, PANASONIC_LENS_TYPE, TYPE_ASCII};
use super::nikon::{NIKON_ACTIVE_D_LIGHTING, NIKON_WORLD_TIME};
use super::olympus::{
    OLYMPUS_ART_FILTER, OLYMPUS_CAMERA_SETTINGS, OLYMPUS_GRADATION, OLYMPUS_PICTURE_MODE,
    OLYMPUS_SCENE_MODE, OLYMPUS_SHADING_COMPENSATION, OLYMPUS_STACKED_IMAGE, OLYMPUS_TONE_LEVEL,
};
use super::panasonic::{
    PANASONIC_HDR, PANASONIC_INTELLIGENT_D_RANGE, PANASONIC_JPG_FROM_RAW, PANASONIC_PHOTO_STYLE,
    PANASONIC_SHADING_COMPENSATION, PANASONIC_SHOOTING_MODE,
};
use super::sony::{
    SONY_AUTO_HDR, SONY_CREATIVE_STYLE, SONY_DYNAMIC_RANGE_OPTIMIZER, SONY_INTELLIGENT_AUTO,
    SONY_PICTURE_EFFECT, SONY_SCENE_MODE, SONY_VIGNETTING_CORRECTION,
};
use super::tiff::{TAG_EXIF_IFD, TAG_MAKE, TAG_MAKER_NOTE, TAG_MODEL};
use crate::error::Result;

pub(super) const SHORT: u16 = 3;
pub(super) const LONG: u16 = 4;
pub(super) const UNDEFINED: u16 = 7;
pub(super) const SSHORT: u16 = 8;
pub(super) const SLONG: u16 = 9;

/// A little-endian IFD at `start` within a buffer that begins at
/// `base` bytes before it, entries sorted by tag, values that do
/// not fit in four bytes stored after the IFD. Offsets are counted
/// from the buffer's start.
pub(super) fn ifd_bytes(start: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    ifd_bytes_in(start, entries, false)
}

/// As [`ifd_bytes`], big-endian when `big`; the values' own bytes
/// are written as given.
pub(super) fn ifd_bytes_in(
    start: usize,
    entries: &[(u16, u16, u32, Vec<u8>)],
    big: bool,
) -> Vec<u8> {
    let u16b = |v: u16| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut entries = entries.to_vec();
    entries.sort_by_key(|e| e.0);
    let table = 2 + 12 * entries.len() + 4;
    let mut out = Vec::new();
    let mut data = Vec::new();
    out.extend_from_slice(&u16b(entries.len() as u16));
    for (tag, typ, count, bytes) in &entries {
        out.extend_from_slice(&u16b(*tag));
        out.extend_from_slice(&u16b(*typ));
        out.extend_from_slice(&u32b(*count));
        if bytes.len() <= 4 {
            let mut inline = bytes.clone();
            inline.resize(4, 0);
            out.extend_from_slice(&inline);
        } else {
            let at = start + table + data.len();
            out.extend_from_slice(&u32b(at as u32));
            data.extend_from_slice(bytes);
            if data.len() % 2 == 1 {
                data.push(0);
            }
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&data);
    out
}

pub(super) fn tiff(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend(ifd_bytes(8, entries));
    out
}

pub(super) fn i16s(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_le_bytes()).collect()
}

pub(super) fn i32s(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// A Canon maker note with a Picture Style, the LightingOpt flags
/// and optionally VignettingCorr2.
pub(super) fn canon_note(
    style: i16,
    alo: i32,
    htp: i32,
    lio_peripheral: i32,
    vig2: Option<i32>,
) -> CameraStyle {
    let mut processing = vec![0i16; 14];
    processing[0] = 28;
    processing[9] = 5200;
    processing[CANON_PICTURE_STYLE] = style;
    let mut opt = vec![0i32; 12];
    opt[0] = 48;
    opt[CANON_PERIPHERAL_ILLUMINATION] = lio_peripheral;
    opt[CANON_AUTO_LIGHTING_OPTIMIZER] = alo;
    opt[CANON_HIGHLIGHT_TONE_PRIORITY] = htp;
    opt[10] = 1;
    let mut entries = vec![
        (CANON_PROCESSING_INFO, SSHORT, 14, i16s(&processing)),
        (
            CANON_PICTURE_STYLE_USER_DEF,
            SHORT,
            3,
            i16s(&[0x81, 0x87, 0x85]),
        ),
        (CANON_LIGHTING_OPT, SLONG, 12, i32s(&opt)),
    ];
    if let Some(v) = vig2 {
        let mut vig = vec![0i32; 10];
        vig[0] = 40;
        vig[CANON_PERIPHERAL_LIGHTING] = v;
        vig[6] = 1;
        entries.push((CANON_VIGNETTING_CORR2, SLONG, 10, i32s(&vig)));
    }
    let bytes = tiff(&entries);
    let reader = GenericTiffReader::new_with_buffer(&bytes, 0, 0, None).unwrap();
    canon_from_note(&reader)
}

/// A Fujifilm maker note: the header, then the IFD at 12 with
/// offsets from the note's start.
pub(super) fn fuji_note(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut note = b"FUJIFILM".to_vec();
    note.extend_from_slice(&12u32.to_le_bytes());
    note.extend(ifd_bytes(12, entries));
    note
}

pub(super) fn short(tag: u16, v: u16) -> (u16, u16, u32, Vec<u8>) {
    (tag, SHORT, 1, v.to_le_bytes().to_vec())
}

pub(super) const BYTE: u16 = TYPE_BYTE;

pub(super) const ASCII: u16 = 2;

pub(super) fn ascii(tag: u16, text: &str) -> (u16, u16, u32, Vec<u8>) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    (tag, ASCII, bytes.len() as u32, bytes)
}

pub(super) fn long(tag: u16, v: u32) -> (u16, u16, u32, Vec<u8>) {
    (tag, LONG, 1, v.to_le_bytes().to_vec())
}

/// A little-endian TIFF raw: IFD0 with the Make and a pointer to an
/// Exif IFD that holds one maker note, `note(at)` built for its
/// place `at` in the file.
pub(super) fn raw_file(make: &str, note: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
    raw_file_with(make, &[], note)
}

/// [`raw_file`] with more entries in IFD0.
pub(super) fn raw_file_with(
    make: &str,
    more: &[(u16, u16, u32, Vec<u8>)],
    note: impl Fn(usize) -> Vec<u8>,
) -> Vec<u8> {
    let ifd0 = |exif: u32| {
        let mut entries = vec![ascii(TAG_MAKE, make), long(TAG_EXIF_IFD, exif)];
        entries.extend_from_slice(more);
        ifd_bytes(8, &entries)
    };
    let exif_at = 8 + ifd0(0).len();
    let note = note(exif_at + 2 + 12 + 4);
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend(ifd0(exif_at as u32));
    out.extend(ifd_bytes(
        exif_at,
        &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
    ));
    out
}

pub(super) fn read_bytes(bytes: Vec<u8>) -> Result<Option<CameraStyle>> {
    read_stream(Cursor::new(bytes))
}

/// A Picture Control record of `version` with a name, a base, and
/// contrast and saturation bytes, every other adjustment at 0x80.
pub(super) fn picture_control(
    version: &str,
    name: &str,
    base: &str,
    contrast: u8,
    sat: u8,
) -> Vec<u8> {
    let (name_at, base_at, c_at, s_at, len) = match &version[..2] {
        "01" => (4, 24, 51, 53, 58),
        "02" => (4, 24, 55, 59, 68),
        _ => (8, 28, 63, 67, 76),
    };
    let mut pc = vec![0x80u8; len];
    pc[..4].copy_from_slice(version.as_bytes());
    if version.starts_with("03") {
        pc[4..8].copy_from_slice(version.as_bytes());
    }
    for (at, text) in [(name_at, name), (base_at, base)] {
        pc[at..at + 20].fill(0);
        pc[at..at + text.len()].copy_from_slice(text.as_bytes());
    }
    pc[c_at] = contrast;
    pc[s_at] = sat;
    pc
}

/// A NEF with a Nikon maker note, its TIFF big-endian as the
/// cameras write it, holding the tags given (values big-endian).
pub(super) fn nef(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let entries = entries.to_vec();
    raw_file("NIKON CORPORATION", move |_| {
        let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
        note.extend_from_slice(&8u32.to_be_bytes());
        note.extend(ifd_bytes_in(8, &entries, true));
        note
    })
}

pub(super) fn be_short(tag: u16, v: u16) -> (u16, u16, u32, Vec<u8>) {
    (tag, SHORT, 1, v.to_be_bytes().to_vec())
}

/// A NEF whose Nikon note holds `entries`, the note's TIFF in
/// big-endian when `big` and little-endian when not, its values
/// written as given; the file around it is little-endian.
pub(super) fn nef_in(entries: &[(u16, u16, u32, Vec<u8>)], big: bool) -> Vec<u8> {
    let entries = entries.to_vec();
    raw_file("NIKON CORPORATION", move |_| {
        let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
        if big {
            note.extend_from_slice(b"MM\0*");
            note.extend_from_slice(&8u32.to_be_bytes());
        } else {
            note.extend_from_slice(b"II*\0");
            note.extend_from_slice(&8u32.to_le_bytes());
        }
        note.extend(ifd_bytes_in(8, &entries, big));
        note
    })
}

/// A World Time record: the zone in minutes in the given byte
/// order, the daylight saving byte, and a date format of 0.
pub(crate) fn world_time(zone: i16, daylight: u8, big: bool) -> Vec<u8> {
    let mut record = if big {
        zone.to_be_bytes().to_vec()
    } else {
        zone.to_le_bytes().to_vec()
    };
    record.extend([daylight, 0]);
    record
}

/// A NEF whose note carries `record` as its World Time, UNDEFINED
/// as the cameras write it, or no World Time for `None`, beside
/// one other tag.
pub(crate) fn nef_with_world_time(record: Option<Vec<u8>>, big: bool) -> Vec<u8> {
    let off = if big {
        0u16.to_be_bytes()
    } else {
        0u16.to_le_bytes()
    };
    let mut entries = vec![(NIKON_ACTIVE_D_LIGHTING, SHORT, 1, off.to_vec())];
    if let Some(r) = record {
        entries.push((NIKON_WORLD_TIME, UNDEFINED, r.len() as u32, r));
    }
    nef_in(&entries, big)
}

/// An ARW: a bare little-endian IFD for the note, offsets from the
/// file's start.
pub(super) fn arw(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
    let entries = entries.to_vec();
    read_bytes(raw_file("SONY", move |at| ifd_bytes(at, &entries)))
        .unwrap()
        .unwrap()
}

pub(super) fn sony_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
    vec![
        ascii(SONY_CREATIVE_STYLE, "Neutral"),
        long(SONY_DYNAMIC_RANGE_OPTIMIZER, 0),
        long(SONY_AUTO_HDR, 0),
        long(SONY_SCENE_MODE, 0),
        short(SONY_INTELLIGENT_AUTO, 0),
        short(SONY_PICTURE_EFFECT, 0),
        long(SONY_VIGNETTING_CORRECTION, 2),
    ]
}

pub(super) fn sony_with(tag: u16, entry: Option<(u16, u16, u32, Vec<u8>)>) -> CameraStyle {
    let mut entries: Vec<_> = sony_base().into_iter().filter(|e| e.0 != tag).collect();
    entries.extend(entry);
    arw(&entries)
}

/// The bytes of [`rw2`]'s file.
pub(super) fn rw2_bytes(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let entries = entries.to_vec();
    let exif = raw_file("Panasonic", move |at| {
        let mut note = b"Panasonic\0\0\0".to_vec();
        note.extend(ifd_bytes(at + 12, &entries));
        note
    });
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(exif);
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    jpeg.extend(app1);
    jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
    let mut out = b"IIU\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend(ifd_bytes(
        8,
        &[
            (PANASONIC_JPG_FROM_RAW, UNDEFINED, jpeg.len() as u32, jpeg),
            ascii(TAG_MAKE, "Panasonic"),
        ],
    ));
    out
}

pub(super) fn panasonic_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
    vec![
        short(PANASONIC_SHOOTING_MODE, 11),
        short(PANASONIC_INTELLIGENT_D_RANGE, 0),
        short(PANASONIC_PHOTO_STYLE, 3),
        short(PANASONIC_SHADING_COMPENSATION, 1),
        short(PANASONIC_HDR, 0),
    ]
}

pub(super) fn sshorts(tag: u16, v: &[i16]) -> (u16, u16, u32, Vec<u8>) {
    (tag, SSHORT, v.len() as u32, i16s(v))
}

pub(super) fn shorts(tag: u16, v: &[u16]) -> (u16, u16, u32, Vec<u8>) {
    let bytes = v.iter().flat_map(|n| n.to_le_bytes()).collect();
    (tag, SHORT, v.len() as u32, bytes)
}

/// Camera Settings as the OM-1 heads carry them: Vivid, Gradation
/// Normal, no Art Filter, Standard (no scene), a single frame, no
/// highlight or shadow control, shading compensation off.
pub(super) fn olympus_base() -> Vec<(u16, u16, u32, Vec<u8>)> {
    let mut levels = vec![0i16; 28];
    for (i, kind) in [-31999i16, -31998, -31997].into_iter().enumerate() {
        levels[4 * i..4 * i + 4].copy_from_slice(&[kind, 0, -7, 7]);
    }
    vec![
        shorts(OLYMPUS_PICTURE_MODE, &[1, 2]),
        sshorts(OLYMPUS_GRADATION, &[0, -1, 1, 0]),
        shorts(OLYMPUS_ART_FILTER, &[0, 0, 0, 0]),
        short(OLYMPUS_SCENE_MODE, 0),
        short(OLYMPUS_SHADING_COMPENSATION, 0),
        (OLYMPUS_STACKED_IMAGE, LONG, 2, vec![0; 8]),
        sshorts(OLYMPUS_TONE_LEVEL, &levels),
    ]
}

/// An ORF with a maker note of the given header ("OM SYSTEM",
/// "OLYMPUS" or the first bodies' "OLYMP") whose Camera Settings
/// hold `cs`, little-endian.
pub(super) fn orf_with(
    make: &str,
    header: &'static [u8],
    cs: &[(u16, u16, u32, Vec<u8>)],
) -> Vec<u8> {
    let cs = cs.to_vec();
    raw_file(make, move |at| {
        // OLYMP's offsets count from the file's start, the others'
        // from the note's.
        let base = if header.starts_with(b"OLYMP\0") {
            at
        } else {
            0
        };
        let main_at = header.len();
        let cs_at = main_at + 18;
        let mut note = header.to_vec();
        note.extend(ifd_bytes(
            base + main_at,
            &[long(OLYMPUS_CAMERA_SETTINGS, (base + cs_at) as u32)],
        ));
        note.extend(ifd_bytes(base + cs_at, &cs));
        note
    })
}

pub(super) const OM_SYSTEM: &[u8] = b"OM SYSTEM\0\0\0II\x04\0";

pub(super) fn orf(cs: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
    read_bytes(orf_with("OM Digital Solutions", OM_SYSTEM, cs))
        .unwrap()
        .unwrap()
}

/// A lens name as a maker note's ASCII entry: the bytes as given,
/// a NUL after them.
pub(super) fn lens_entry(tag: u16, name: &[u8]) -> (u16, u16, u32, Vec<u8>) {
    let mut bytes = name.to_vec();
    bytes.push(0);
    (tag, TYPE_ASCII, bytes.len() as u32, bytes)
}

/// An RW2 whose embedded JPEG's maker note names its lens `name`
/// in LensType, as a body before the Camera IFD writes it.
pub(crate) fn rw2_lensed(name: &[u8]) -> Vec<u8> {
    let mut entries = panasonic_base();
    entries.push(lens_entry(PANASONIC_LENS_TYPE, name));
    rw2_bytes(&entries)
}

/// An ORF of `make` whose maker note's Equipment names its lens
/// `name` in LensModel.
pub(crate) fn orf_lensed(make: &str, name: &[u8]) -> Vec<u8> {
    let entry = lens_entry(OLYMPUS_LENS_MODEL, name);
    raw_file(make, move |_| {
        let main_at = OM_SYSTEM.len();
        let eq_at = main_at + 18;
        let mut note = OM_SYSTEM.to_vec();
        note.extend(ifd_bytes(main_at, &[long(OLYMPUS_EQUIPMENT, eq_at as u32)]));
        note.extend(ifd_bytes(eq_at, std::slice::from_ref(&entry)));
        note
    })
}

/// An ORF from `model` whose Camera Settings say `stacked`, or say
/// nothing of it for none.
pub(crate) fn orf_stacked(make: &str, model: &str, stacked: Option<[i32; 2]>) -> Vec<u8> {
    let cs: Vec<_> = stacked
        .map(|v| (OLYMPUS_STACKED_IMAGE, LONG, 2, i32s(&v)))
        .into_iter()
        .collect();
    raw_file_with(make, &[ascii(TAG_MODEL, model)], move |_| {
        let cs_at = OM_SYSTEM.len() + 18;
        let mut note = OM_SYSTEM.to_vec();
        note.extend(ifd_bytes(
            OM_SYSTEM.len(),
            &[long(OLYMPUS_CAMERA_SETTINGS, cs_at as u32)],
        ));
        note.extend(ifd_bytes(cs_at, &cs));
        note
    })
}
