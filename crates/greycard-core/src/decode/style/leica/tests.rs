use super::*;
use std::path::Path;

use super::super::tests::{
    ASCII, BYTE, LONG, SHORT, UNDEFINED, ascii, be_short, ifd_bytes, ifd_bytes_in, long,
    read_bytes, shorts,
};
use super::super::tiff::{TAG_EXIF_IFD, TAG_MAKE, TAG_MAKER_NOTE};

/// The IFD0 entries of an M11's own DNG beside its Make: the Model,
/// the mosaic's Photometric and the DNG version.
fn m11_ifd0(model: &str) -> Vec<(u16, u16, u32, Vec<u8>)> {
    vec![
        ascii(TAG_MODEL, model),
        shorts(TAG_PHOTOMETRIC, &[PHOTOMETRIC_CFA as u16]),
        (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
    ]
}

/// A Leica DNG as an M11 lays out its style: IFD0 with the Make and
/// `ifd0`, an Exif IFD with `exif` (every value inline) and the
/// maker note `note(at)` built for its place `at` in the file.
fn leica_file(
    ifd0: &[(u16, u16, u32, Vec<u8>)],
    exif: &[(u16, u16, u32, Vec<u8>)],
    note: impl Fn(usize) -> Vec<u8>,
) -> Vec<u8> {
    assert!(exif.iter().all(|e| e.3.len() <= 4));
    let first = |at: u32| {
        let mut entries = vec![ascii(TAG_MAKE, "Leica Camera AG"), long(TAG_EXIF_IFD, at)];
        entries.extend_from_slice(ifd0);
        ifd_bytes(8, &entries)
    };
    let exif_at = 8 + first(0).len();
    let note = note(exif_at + 2 + 12 * (exif.len() + 1) + 4);
    let mut entries = exif.to_vec();
    entries.push((TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note));
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend(first(exif_at as u32));
    out.extend(ifd_bytes(exif_at, &entries));
    out
}

/// An M11's maker note at `at`: the header and an IFD of `entries`.
fn leica_note(at: usize, entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    [&LEICA_NOTE_HEAD[..], &ifd_bytes(at + 8, entries)].concat()
}

/// The film style entry with `code` as its first byte, and a
/// neighbor the reader passes over.
fn leica_styled(code: u8) -> Vec<(u16, u16, u32, Vec<u8>)> {
    vec![
        (LEICA_FILM_STYLE, BYTE, 4, vec![code, 0, 0, 0]),
        (0x0412, LONG, 1, 2u32.to_le_bytes().to_vec()),
    ]
}

fn m11_style(code: u8) -> CameraStyle {
    let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
        leica_note(at, &leica_styled(code))
    });
    read_bytes(file).unwrap().unwrap()
}

/// Where the scrubbed M11 head keeps its film style: the value field
/// of the note IFD's entry 25 (the note at 6144, its IFD at 6152,
/// entries from 6154, twelve bytes each, the value eight bytes in),
/// found by walking the head's IFDs to the entry tagged 0x0411. The
/// five frames the head was cut from differed in this byte alone.
const M11_HEAD_STYLE_AT: usize = 6154 + 12 * 25 + 8;

/// The scrubbed head of an M11 DNG shot in Standard, read as it is
/// and with its film style byte set to each other style's code:
/// each a fixed style and a group of its own. The head is cut at
/// 6,542 bytes, after the maker note's IFD, with every byte zeroed
/// but the TIFF header, the tag, type, and count of each entry of
/// IFD0, the Exif IFD, and the note's IFD, the value fields the
/// reader follows or reads (Make, Model, Photometric, the Exif
/// pointer, the DNG version, the maker note, and the film style),
/// the Make and Model, and the note's 8-byte header: 531 bytes not
/// zero, and no picture, preview, date, name, or serial number.
#[test]
fn m11_heads_read_their_film_styles() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scrubbed-m11-head.DNG");
    let head = std::fs::read(&path).unwrap();
    let entry = M11_HEAD_STYLE_AT - 8;
    assert_eq!(head[entry..entry + 2], LEICA_FILM_STYLE.to_le_bytes());
    assert_eq!(head[M11_HEAD_STYLE_AT], 1);
    let read = CameraStyle::read(&path).unwrap().unwrap();
    assert_eq!(read.style.as_deref(), Some("Standard"));
    for (code, name) in [
        (1, "Standard"),
        (2, "Vivid"),
        (3, "Natural"),
        (4, "Monochrom"),
        (5, "Monochrom High Contrast"),
    ] {
        let mut file = head.clone();
        file[M11_HEAD_STYLE_AT] = code;
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!(s.maker, Maker::Leica, "{name}");
        assert_eq!(s.style.as_deref(), Some(name), "{name}");
        assert!(s.adaptive.is_empty() && s.base.is_none(), "{name}");
        assert_eq!(s.peripheral_correction, None, "{name}");
        assert!(s.is_fixed(), "{name}");
        assert_eq!(s.group_key(), Some(format!("Leica {name}")), "{name}");
    }
}

/// Each film style code by the camera's name for it; a code we have
/// not seen is named by its number and is no group; a note with no
/// film style is the maker and no style.
#[test]
fn m11_film_styles_by_code() {
    for (code, name) in [
        (1, "Standard"),
        (2, "Vivid"),
        (3, "Natural"),
        (4, "Monochrom"),
        (5, "Monochrom High Contrast"),
    ] {
        let s = m11_style(code);
        assert_eq!(s.style.as_deref(), Some(name));
        assert!(s.is_fixed());
    }
    for code in [0, 6, 255] {
        let s = m11_style(code);
        assert_eq!(s.style, Some(format!("Unknown ({code})")));
        assert!(!s.style_fixed);
        assert_eq!(s.group_key(), None);
    }
    let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
        leica_note(at, &leica_styled(1)[1..])
    });
    let s = read_bytes(file).unwrap().unwrap();
    assert_eq!((s.maker, s.style.as_deref()), (Maker::Leica, None));
    assert_eq!(s.group_key(), None);
}

/// The film style is read only from a BYTE entry that holds a byte:
/// one of another type, even with the same code first, or with a
/// count of zero, is no style.
#[test]
fn an_m11_film_style_of_another_type_or_no_bytes_is_not_read() {
    for entry in [
        (LEICA_FILM_STYLE, SHORT, 2, vec![1, 0, 0, 0]),
        (LEICA_FILM_STYLE, LONG, 1, vec![1, 0, 0, 0]),
        (LEICA_FILM_STYLE, UNDEFINED, 4, vec![1, 0, 0, 0]),
        (LEICA_FILM_STYLE, ASCII, 2, vec![b'1', 0, 0, 0]),
        (LEICA_FILM_STYLE, BYTE, 0, vec![1, 0, 0, 0]),
    ] {
        let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
            leica_note(at, std::slice::from_ref(&entry))
        });
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!(
            (s.maker, s.style.as_deref()),
            (Maker::Leica, None),
            "{entry:?}"
        );
        assert_eq!(s.group_key(), None, "{entry:?}");
    }
}

/// A big-endian file of the M11's layout: its note's IFD is read in
/// the file's byte order, and a note IFD that says more entries than
/// the file holds is an error, as in a little-endian one.
#[test]
fn a_big_endian_m11_note_is_read_in_its_byte_order() {
    let file = |entries: u16| {
        let ifd0 = |exif_at: u32| {
            [
                ascii(TAG_MAKE, "Leica Camera AG"),
                ascii(TAG_MODEL, "LEICA M11"),
                be_short(TAG_PHOTOMETRIC, PHOTOMETRIC_CFA as u16),
                (TAG_EXIF_IFD, LONG, 1, exif_at.to_be_bytes().to_vec()),
                (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
            ]
        };
        let exif_at = 8 + ifd_bytes_in(8, &ifd0(0), true).len();
        let ifd0 = ifd0(exif_at as u32);
        let note_at = exif_at + 2 + 12 + 4;
        let mut note = LEICA_NOTE_HEAD.to_vec();
        note.extend(ifd_bytes_in(
            note_at + 8,
            &[(LEICA_FILM_STYLE, BYTE, 4, vec![3, 0, 0, 0])],
            true,
        ));
        note[8..10].copy_from_slice(&entries.to_be_bytes());
        let exif = [(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)];
        let mut out = b"MM\0*".to_vec();
        out.extend_from_slice(&8u32.to_be_bytes());
        out.extend(ifd_bytes_in(8, &ifd0, true));
        assert_eq!(out.len(), exif_at);
        out.extend(ifd_bytes_in(exif_at, &exif, true));
        out
    };
    let s = read_bytes(file(1)).unwrap().unwrap();
    assert_eq!(s.style.as_deref(), Some("Natural"));
    assert!(s.is_fixed());
    let err = read_bytes(file(5000)).unwrap_err().to_string();
    assert!(err.contains("maker note"), "{err}");
}

/// The Exif Contrast and Saturation an M11 writes when either is
/// moved off zero (Soft or Hard, Low or High) leave the frame in
/// its style's group, as other makers' fixed steps do.
#[test]
fn m11_contrast_and_saturation_leave_the_style_its_group() {
    let contrast = |v: u16| shorts(0xa408, &[v]);
    let saturation = |v: u16| shorts(0xa409, &[v]);
    for exif in [
        vec![contrast(0), saturation(0)],
        vec![contrast(1), saturation(0)],
        vec![contrast(2), saturation(0)],
        vec![contrast(0), saturation(1)],
        vec![contrast(0), saturation(2)],
    ] {
        let file = leica_file(&m11_ifd0("LEICA M11"), &exif, |at| {
            leica_note(at, &leica_styled(1))
        });
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!(s.group_key().as_deref(), Some("Leica Standard"), "{exif:?}");
        assert!(s.is_fixed(), "{exif:?}");
    }
}

/// Where the note's layout is not known to be the M11's, the file is
/// the maker and no style: another body, another header, no note,
/// and a DNG that is not the camera's own (no DNG version, a first
/// IFD that is not the mosaic, the raw it was made from named, or
/// private data, as a merge of ours carries).
#[test]
fn a_leica_note_of_another_layout_is_not_read() {
    let bare = |file: Vec<u8>| {
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!((s.maker, s.style.as_deref()), (Maker::Leica, None));
        assert_eq!(s.group_key(), None);
    };
    let styled = |at| leica_note(at, &leica_styled(2));
    for model in [
        "LEICA M10",
        "LEICA M11-P",
        "LEICA Q3",
        "LEICA M11 Monochrom",
        "",
    ] {
        bare(leica_file(&m11_ifd0(model), &[], styled));
    }
    bare(leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
        let mut note = styled(at);
        note[7] = 0xff;
        note
    }));
    bare(leica_file(&m11_ifd0("LEICA M11"), &[], |_| {
        b"LEICA".to_vec()
    }));
    let mut no_note = b"II*\0".to_vec();
    no_note.extend_from_slice(&8u32.to_le_bytes());
    let mut entries = m11_ifd0("LEICA M11");
    entries.push(ascii(TAG_MAKE, "Leica Camera AG"));
    no_note.extend(ifd_bytes(8, &entries));
    bare(no_note);

    let without = |tag: u16| -> Vec<_> {
        m11_ifd0("LEICA M11")
            .into_iter()
            .filter(|e| e.0 != tag)
            .collect()
    };
    bare(leica_file(&without(TAG_DNG_VERSION), &[], styled));
    bare(leica_file(&without(TAG_PHOTOMETRIC), &[], styled));
    let linear = [
        without(TAG_PHOTOMETRIC),
        vec![shorts(TAG_PHOTOMETRIC, &[34892])],
    ]
    .concat();
    bare(leica_file(&linear, &[], styled));
    for more in [
        ascii(TAG_ORIGINAL_RAW_FILE_NAME, "X.DNG"),
        (TAG_DNG_PRIVATE_DATA, BYTE, 6, b"greyc\0".to_vec()),
    ] {
        let ifd0 = [m11_ifd0("LEICA M11"), vec![more]].concat();
        bare(leica_file(&ifd0, &[], styled));
    }
}

/// A damaged M11 note is an error, never a panic: an IFD that says
/// more entries than any holds, and every cut of a whole file short.
#[test]
fn a_damaged_m11_note_is_an_error() {
    let file = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
        let mut note = leica_note(at, &leica_styled(1));
        note[8..10].copy_from_slice(&5000u16.to_le_bytes());
        note
    });
    let err = read_bytes(file).unwrap_err().to_string();
    assert!(err.contains("maker note"), "{err}");

    let whole = leica_file(&m11_ifd0("LEICA M11"), &[], |at| {
        leica_note(at, &leica_styled(4))
    });
    let fixed = read_bytes(whole.clone()).unwrap().unwrap();
    assert_eq!(fixed.style.as_deref(), Some("Monochrom"));
    for len in 0..whole.len() {
        // Ok or an error; a cut that leaves the film style's entry
        // whole reads it.
        if let Ok(Some(s)) = read_bytes(whole[..len].to_vec()) {
            assert!(s.style.is_none() || s == fixed, "cut at {len}: {s:?}");
        }
    }
}
