use super::super::camera_style::camera_style_bytes;
use super::super::tests::{
    BYTE, LONG, SHORT, UNDEFINED, ascii, ifd_bytes, ifd_bytes_in, long, read_bytes, shorts, tiff,
};
use super::super::tiff::{TAG_EXIF_IFD, TAG_MAKER_NOTE};
use super::*;

// Ricoh GR. The byte patterns are a GR III HDF's, as its notes hold
// them; no file's bytes beyond these values.

/// 0x0247 as a GR writes it for a color style at its defaults: nine
/// parameters at 0, two words of 0x8000, and the eleven that never
/// change.
fn gr_words() -> [i16; 22] {
    let mut w = [0i16; 22];
    w[7] = i16::MIN;
    w[8] = i16::MIN;
    for (i, &v) in RICOH_PARAMS_REST.iter().enumerate() {
        w[11 + i] = v as i16;
    }
    w
}

/// The parameters with each `(word, value)` set, as UNDEFINED.
fn gr_params(sets: &[(usize, i16)]) -> Option<(u16, u32, Vec<u8>)> {
    let mut w = gr_words();
    for &(i, v) in sets {
        w[i] = v;
    }
    let b: Vec<u8> = w.iter().flat_map(|v| v.to_le_bytes()).collect();
    Some((UNDEFINED, b.len() as u32, b))
}

/// A GR's maker note entries in their plain state: Standard (or
/// `code`), every parameter at its default, the white balance
/// unshifted, both corrections off, and the peripheral correction on.
fn gr_entries(code: u16) -> Vec<(u16, u16, u32, Vec<u8>)> {
    let mut color = vec![0u8; 18];
    color[0] = 0x7b;
    color[1] = 0x20;
    let params = gr_params(&[]).unwrap();
    vec![
        shorts(RICOH_IMAGE_CONTROL, &[code]),
        (RICOH_HIGHLIGHT_CORRECTION, UNDEFINED, 4, vec![0, 0, 0, 0]),
        (RICOH_SHADOW_CORRECTION, BYTE, 2, vec![0, 0]),
        (RICOH_LENS_CORR, BYTE, 4, vec![0, 0, 1, 0]),
        (RICOH_COLOR_INFO, UNDEFINED, 18, color),
        (RICOH_IMAGE_CONTROL_PARAMS, params.0, params.1, params.2),
        (0x0005, LONG, 1, 7u32.to_le_bytes().to_vec()),
    ]
}

/// `entries` with `tag`'s value replaced, or dropped for `None`.
fn gr_with(
    mut entries: Vec<(u16, u16, u32, Vec<u8>)>,
    tag: u16,
    value: Option<(u16, u32, Vec<u8>)>,
) -> Vec<(u16, u16, u32, Vec<u8>)> {
    entries.retain(|e| e.0 != tag);
    if let Some((typ, count, bytes)) = value {
        entries.push((tag, typ, count, bytes));
    }
    entries
}

/// A Ricoh-style maker note: "RICOH\0II" and an IFD whose offsets
/// count from the header.
fn gr_note(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    [&b"RICOH\0II"[..], &ifd_bytes(8, entries)].concat()
}

/// A GR DNG of `model` with `note` in IFD0's DNGPrivateData and
/// `more` beside it.
fn gr_dng(model: &str, note: Vec<u8>, more: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut entries = vec![
        ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
        ascii(TAG_MODEL, model),
        (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
        (TAG_DNG_PRIVATE_DATA, BYTE, note.len() as u32, note),
    ];
    entries.extend_from_slice(more);
    tiff(&entries)
}

fn gr_style(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
    read_bytes(gr_dng("RICOH GR III", gr_note(entries), &[]))
        .unwrap()
        .unwrap()
}

/// Each Image Control code is named. The five whose parameters we
/// read group under "Ricoh" and the name, fixed in their plain state;
/// the others, whose parameters we do not read, and HDR Tone, which
/// maps each scene its own way, are not fixed and of no group.
#[test]
fn a_gr_names_its_image_control() {
    let names = [
        "Standard",
        "Vivid",
        "Monotone",
        "Soft Monotone",
        "Hard Monotone",
        "Hi-Contrast B&W",
        "Positive Film",
        "Bleach Bypass",
        "Retro",
        "HDR Tone",
        "Cross Processing",
        "Negative Film",
    ];
    for (i, name) in names.into_iter().enumerate() {
        let s = gr_style(&gr_entries(256 + i as u16));
        assert_eq!((s.maker, s.style.as_deref()), (Maker::Ricoh, Some(name)));
        assert_eq!(s.peripheral_correction, Some(true), "{name}");
        if !matches!(
            name,
            "Standard" | "Vivid" | "Positive Film" | "Retro" | "Negative Film"
        ) {
            assert_eq!(s.group_key(), None, "{name}");
            assert_eq!(
                s.summary(),
                format!("Ricoh {name}, no group: style not fixed; peripheral correction on")
            );
        } else {
            assert!(s.is_fixed(), "{name}: {s:?}");
            assert_eq!(s.group_key(), Some(format!("Ricoh {name}")));
            assert_eq!(
                s.summary(),
                format!("Ricoh {name} (fixed); peripheral correction on")
            );
        }
    }
}

/// A code we have no name for, or a Pentax body's tone, is no style
/// we would guess at: `Unknown`, of no group. A style tag of a type
/// not read, or missing, is no style.
#[test]
fn a_gr_code_not_named_is_no_group() {
    for code in [0u16, 7, 255, 268, 0x8000, 0xffff] {
        let s = gr_style(&gr_entries(code));
        assert_eq!(s.style, Some(format!("Unknown ({code})")));
        assert_eq!(s.group_key(), None, "{code}");
        assert!(!s.is_fixed());
    }
    let as_long = gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL,
        Some((LONG, 1, 256u32.to_le_bytes().to_vec())),
    );
    let as_byte = gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL,
        Some((BYTE, 1, vec![6])),
    );
    let gone = gr_with(gr_entries(256), RICOH_IMAGE_CONTROL, None);
    for entries in [as_long, as_byte, gone] {
        let s = gr_style(&entries);
        assert_eq!((s.style.as_deref(), s.group_key()), (None, None));
        assert!(
            s.summary().starts_with("Ricoh, no style"),
            "{}",
            s.summary()
        );
    }
    // Two bytes in the note's order are the same code as a SHORT.
    let undefined = gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL,
        Some((UNDEFINED, 2, 262u16.to_le_bytes().to_vec())),
    );
    assert_eq!(gr_style(&undefined).style.as_deref(), Some("Positive Film"));
}

/// Each parameter moved to either end keeps the frame in its style's
/// group, not fixed, and reads as that parameter alone: a negative
/// word does not spill into the next.
#[test]
fn a_gr_parameter_reads_alone_at_either_end() {
    for (i, name, _) in RICOH_PARAMS {
        for step in [-4i16, -1, 4] {
            let entries = gr_with(
                gr_entries(256),
                RICOH_IMAGE_CONTROL_PARAMS,
                gr_params(&[(i, step)]),
            );
            let s = gr_style(&entries);
            assert!(s.group_key().is_some() && !s.is_fixed(), "{name} {step}");
            let on: Vec<_> = s.adaptive.iter().filter(|a| a.on).collect();
            assert_eq!(on.len(), 1, "{name} {step}: {on:?}");
            assert_eq!(
                (on[0].name, on[0].value),
                (name, Some(AdaptiveValue::Step(step.into())))
            );
        }
    }
    let s = gr_style(&gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(4, -4)]),
    ));
    assert_eq!(
        s.summary(),
        "Ricoh Standard, not fixed: Contrast (Highlight) -4; peripheral correction on"
    );
}

/// The custom slots' patterns: Negative Film with Saturation +2,
/// Contrast +3, Contrast (Highlight) -4, Contrast (Shadow) -1, and
/// Sharpness +1; Positive Film with High/Low Key -1, Contrast +3,
/// Contrast (Highlight) -1, and Contrast (Shadow) -2. Each groups
/// with its base style, not fixed.
#[test]
fn a_gr_custom_slot_groups_with_its_base() {
    let negative = gr_params(&[(0, 2), (3, 3), (4, -4), (5, -1), (6, 1)]);
    let s = gr_style(&gr_with(
        gr_entries(267),
        RICOH_IMAGE_CONTROL_PARAMS,
        negative,
    ));
    assert_eq!(s.group_key().as_deref(), Some("Ricoh Negative Film"));
    assert_eq!(
        s.summary(),
        "Ricoh Negative Film, not fixed: Saturation +2, Contrast +3, \
         Contrast (Highlight) -4, Contrast (Shadow) -1, Sharpness +1; \
         peripheral correction on"
    );
    let positive = gr_params(&[(2, -1), (3, 3), (4, -1), (5, -2)]);
    let s = gr_style(&gr_with(
        gr_entries(262),
        RICOH_IMAGE_CONTROL_PARAMS,
        positive,
    ));
    assert_eq!(
        s.summary(),
        "Ricoh Positive Film, not fixed: High/Low Key -1, Contrast +3, \
         Contrast (Highlight) -1, Contrast (Shadow) -2; peripheral correction on"
    );
}

/// A word past the range, a word of the eleven that never change
/// changed, or the tag too short or of a type not read, is a
/// parameter not known: no group. 0x8000 is a parameter that does
/// not apply, and leaves the frame fixed.
#[test]
fn a_gr_parameter_word_out_of_pattern_is_not_known() {
    // 0x8000 where it was seen, words 7 and 8, does not apply;
    // anywhere else it is not read.
    let s = gr_style(&gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(7, i16::MIN), (8, i16::MIN)]),
    ));
    assert!(s.is_fixed(), "{s:?}");
    for (i, name, may_not_apply) in RICOH_PARAMS {
        if may_not_apply {
            continue;
        }
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(i, i16::MIN)]),
        ));
        let want = format!("no group: {name} not read");
        assert!(s.summary().contains(&want), "{}", s.summary());
    }
    let s = gr_style(&gr_with(
        gr_entries(262),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(7, 0), (8, 2)]),
    ));
    let line = s.summary();
    assert!(
        line.contains("not fixed: Image Control word 8 +2"),
        "{line}"
    );
    let s = gr_style(&gr_with(
        gr_entries(256),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(3, 5)]),
    ));
    assert!(
        s.summary().contains("no group: Contrast not read"),
        "{}",
        s.summary()
    );
    for i in 11..22 {
        let s = gr_style(&gr_with(
            gr_entries(256),
            RICOH_IMAGE_CONTROL_PARAMS,
            gr_params(&[(i, 3)]),
        ));
        assert!(
            s.summary()
                .contains("no group: Image Control parameters not read"),
            "{i}: {}",
            s.summary()
        );
    }
    let short = gr_params(&[]).map(|(t, _, b)| (t, 42, b[..42].to_vec()));
    for v in [short, Some((LONG, 11, vec![0; 44])), None] {
        let s = gr_style(&gr_with(gr_entries(256), RICOH_IMAGE_CONTROL_PARAMS, v));
        assert_eq!(s.group_key(), None);
    }
}

/// Vivid and Retro, whose parameters a GR IIIx HDF writes in the
/// layout we read, are fixed at zeros and not fixed with any word
/// moved, Retro's word 8 too (what it sets is not known), or with
/// either correction on or the white balance shifted. The styles
/// whose layout we do not read are never fixed, at zeros or in their
/// own layout.
#[test]
fn a_gr_vivid_or_retro_is_fixed_only_at_zeros() {
    for (code, name) in [(257u16, "Vivid"), (264, "Retro")] {
        let group = Some(format!("Ricoh {name}"));
        let s = gr_style(&gr_entries(code));
        assert!(s.is_fixed(), "{name}: {s:?}");
        assert_eq!(s.group_key(), group);
        for (i, word, _) in RICOH_PARAMS {
            for step in [-4i16, 1, 4] {
                let s = gr_style(&gr_with(
                    gr_entries(code),
                    RICOH_IMAGE_CONTROL_PARAMS,
                    gr_params(&[(i, step)]),
                ));
                assert!(!s.is_fixed(), "{name} {word} {step}");
                assert_eq!(s.group_key(), group, "{name} {word} {step}");
            }
        }
        // Word 8 at 0, as a style it applies to may set it, reads as
        // 0x8000 does; out of range, it is not read.
        let zero = gr_params(&[(8, 0)]);
        let s = gr_style(&gr_with(gr_entries(code), RICOH_IMAGE_CONTROL_PARAMS, zero));
        assert!(s.is_fixed(), "{name}: {s:?}");
        let wide = gr_params(&[(8, 5)]);
        let s = gr_style(&gr_with(gr_entries(code), RICOH_IMAGE_CONTROL_PARAMS, wide));
        assert_eq!(s.group_key(), None, "{name}");
        let mut shifted = gr_entries(code);
        for e in &mut shifted {
            if e.0 == RICOH_COLOR_INFO {
                e.3[RICOH_WB_SHIFT_AB] = (-7i8) as u8;
            }
        }
        let shadow = gr_with(
            gr_entries(code),
            RICOH_SHADOW_CORRECTION,
            Some((BYTE, 2, vec![2, 4])),
        );
        let highlight = gr_with(
            gr_entries(code),
            RICOH_HIGHLIGHT_CORRECTION,
            Some((UNDEFINED, 4, vec![1, 2, 0, 0])),
        );
        for entries in [shifted, shadow, highlight] {
            let s = gr_style(&entries);
            assert!(!s.is_fixed(), "{name}: {}", s.summary());
            assert_eq!(s.group_key(), group, "{name}");
        }
    }
    // Retro as a GR IIIx HDF wrote it with the owner's settings.
    let retro = gr_params(&[(2, 2), (3, -3), (6, -3), (8, 1), (9, -3)]);
    let s = gr_style(&gr_with(gr_entries(264), RICOH_IMAGE_CONTROL_PARAMS, retro));
    assert_eq!(
        s.summary(),
        "Ricoh Retro, not fixed: High/Low Key +2, Contrast -3, Sharpness -3, \
         Image Control word 8 +1, Shading -3; peripheral correction on"
    );
    // The unread layout: a word of the eleven that never change
    // changed, as no frame of the layout we read has.
    for code in [258u16, 259, 260, 261, 263, 265, 266] {
        for params in [gr_params(&[]), gr_params(&[(11, 3)])] {
            let s = gr_style(&gr_with(
                gr_entries(code),
                RICOH_IMAGE_CONTROL_PARAMS,
                params,
            ));
            assert!(!s.is_fixed(), "{code}");
            assert_eq!(s.group_key(), None, "{code}");
        }
    }
}

/// Highlight and Shadow Correction as the GR writes them, and the
/// white balance shift; a value we cannot name is not known, and
/// leaves no group.
#[test]
fn a_gr_reads_its_corrections_and_white_balance_shift() {
    let hc = |b: Vec<u8>| {
        let n = b.len() as u32;
        gr_style(&gr_with(
            gr_entries(256),
            RICOH_HIGHLIGHT_CORRECTION,
            Some((UNDEFINED, n, b)),
        ))
    };
    assert!(hc(vec![0, 0, 0, 0]).is_fixed());
    // Auto that the camera did not apply.
    assert!(hc(vec![0, 2, 0, 0]).is_fixed());
    let on = hc(vec![1, 1, 0, 0]).summary();
    assert!(on.contains("not fixed: Highlight Correction On;"), "{on}");
    let auto = hc(vec![1, 2, 0, 0]).summary();
    assert!(
        auto.contains("not fixed: Highlight Correction Auto;"),
        "{auto}"
    );
    for b in [
        vec![0, 1, 0, 0],
        vec![1, 0, 0, 0],
        vec![2, 0, 0, 0],
        vec![1],
        vec![0],
    ] {
        let s = hc(b.clone());
        assert!(
            s.summary()
                .contains("no group: Highlight Correction not read"),
            "{b:?}"
        );
    }

    let sc = |b: Vec<u8>| {
        let n = b.len() as u32;
        gr_style(&gr_with(
            gr_entries(256),
            RICOH_SHADOW_CORRECTION,
            Some((BYTE, n, b)),
        ))
    };
    assert!(sc(vec![0, 0]).is_fixed());
    for (b, level) in [
        (vec![1, 1], "Low"),
        (vec![1, 2], "Medium"),
        (vec![1, 3], "High"),
        (vec![2, 4], "Auto"),
    ] {
        let s = sc(b.clone());
        assert!(s.group_key().is_some(), "{b:?}");
        let want = format!("not fixed: Shadow Correction {level};");
        assert!(s.summary().contains(&want), "{b:?}: {}", s.summary());
    }
    for b in [
        vec![0],
        vec![1],
        vec![2],
        vec![1, 9],
        vec![1, 0],
        vec![0, 1],
    ] {
        assert_eq!(sc(b.clone()).group_key(), None, "{b:?}");
    }

    let mut shifted = vec![0u8; 18];
    shifted[RICOH_WB_SHIFT_AB] = 0xff;
    shifted[RICOH_WB_SHIFT_GM] = 0x02;
    let s = gr_style(&gr_with(
        gr_entries(256),
        RICOH_COLOR_INFO,
        Some((UNDEFINED, 18, shifted)),
    ));
    assert_eq!(s.group_key().as_deref(), Some("Ricoh Standard"));
    assert!(
        s.summary()
            .contains("not fixed: White Balance Shift A-B -1, White Balance Shift G-M +2;")
    );

    let lens = |b: Vec<u8>| {
        let n = b.len() as u32;
        gr_style(&gr_with(
            gr_entries(256),
            RICOH_LENS_CORR,
            Some((BYTE, n, b)),
        ))
    };
    assert_eq!(lens(vec![0, 0, 0, 0]).peripheral_correction, Some(false));
    assert_eq!(lens(vec![0, 0]).peripheral_correction, None);
    assert_eq!(lens(vec![0, 0, 5]).peripheral_correction, None);
    assert_eq!(
        lens(vec![0, 0, 0, 0]).summary(),
        "Ricoh Standard (fixed); peripheral correction off"
    );
}

/// A tag the reader expects and cannot find, or finds too short, is
/// a setting not known: no group, never fixed.
#[test]
fn a_gr_tag_missing_is_not_known() {
    for (tag, short) in [
        (RICOH_HIGHLIGHT_CORRECTION, None),
        (RICOH_SHADOW_CORRECTION, None),
        (RICOH_IMAGE_CONTROL_PARAMS, None),
        (RICOH_COLOR_INFO, Some((UNDEFINED, 17, vec![0; 17]))),
        (RICOH_COLOR_INFO, None),
    ] {
        let gone = gr_style(&gr_with(gr_entries(256), tag, None));
        assert_eq!(gone.group_key(), None, "{tag:04x}");
        assert!(gone.summary().contains("not read"), "{}", gone.summary());
        if let Some(v) = short {
            let s = gr_style(&gr_with(gr_entries(256), tag, Some(v)));
            assert_eq!(s.group_key(), None, "{tag:04x}");
        }
    }
    // The lens's correction missing says nothing either way.
    let s = gr_style(&gr_with(gr_entries(256), RICOH_LENS_CORR, None));
    assert_eq!((s.is_fixed(), s.peripheral_correction), (true, None));
    assert_eq!(s.summary(), "Ricoh Standard (fixed)");
}

/// The note is found as the Exif IFD's MakerNote too, with Pentax's
/// header, and big-endian; a GR IIIx and a GR IV are read as the
/// GR III is.
#[test]
fn a_gr_note_is_found_where_the_dng_keeps_it() {
    let entries = gr_entries(262);
    for model in ["RICOH GR IIIx", "RICOH GR IV", "RICOH GR III HDF"] {
        let s = read_bytes(gr_dng(model, gr_note(&entries), &[]))
            .unwrap()
            .unwrap();
        assert_eq!(
            s.group_key().as_deref(),
            Some("Ricoh Positive Film"),
            "{model}"
        );
    }
    let pentax = [&b"PENTAX \0II"[..], &ifd_bytes(10, &entries)].concat();
    let s = read_bytes(gr_dng("RICOH GR III", pentax, &[]))
        .unwrap()
        .unwrap();
    assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));

    let big: Vec<_> = entries
        .iter()
        .map(|(tag, typ, count, b)| {
            let b = match *typ {
                SHORT => b.chunks(2).flat_map(|c| [c[1], c[0]]).collect(),
                LONG => b.chunks(4).flat_map(|c| [c[3], c[2], c[1], c[0]]).collect(),
                _ if *tag == RICOH_IMAGE_CONTROL_PARAMS => {
                    b.chunks(2).flat_map(|c| [c[1], c[0]]).collect()
                }
                _ => b.clone(),
            };
            (*tag, *typ, *count, b)
        })
        .collect();
    let note = [&b"RICOH\0MM"[..], &ifd_bytes_in(8, &big, true)].concat();
    let s = read_bytes(gr_dng("RICOH GR III", note, &[]))
        .unwrap()
        .unwrap();
    assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));
    assert!(s.is_fixed(), "{s:?}");

    // In the Exif IFD instead, with other private data in IFD0.
    let note = gr_note(&entries);
    let first = |at: u32| {
        ifd_bytes(
            8,
            &[
                ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
                ascii(TAG_MODEL, "RICOH GR III"),
                (TAG_DNG_VERSION, BYTE, 4, vec![1, 4, 0, 0]),
                (TAG_DNG_PRIVATE_DATA, BYTE, 8, b"Other\0\0\0".to_vec()),
                long(TAG_EXIF_IFD, at),
            ],
        )
    };
    let exif_at = 8 + first(0).len();
    let mut file = b"II*\0".to_vec();
    file.extend_from_slice(&8u32.to_le_bytes());
    file.extend(first(exif_at as u32));
    file.extend(ifd_bytes(
        exif_at,
        &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
    ));
    let s = read_bytes(file.clone()).unwrap().unwrap();
    assert_eq!(s.group_key().as_deref(), Some("Ricoh Positive Film"));
    let lines = style_debug_stream(Cursor::new(file)).unwrap();
    assert!(lines[0].contains("MakerNote RICOH II"), "{}", lines[0]);
}

/// A Pentax body of Ricoh's make is not read, as before; a GR's DNG
/// a converter wrote, or one with no note we read, is the maker and
/// no style.
#[test]
fn a_gr_dng_not_the_cameras_own_has_no_style() {
    let note = gr_note(&gr_entries(256));
    assert_eq!(
        read_bytes(gr_dng("PENTAX K-1", note.clone(), &[])).unwrap(),
        None
    );
    assert_eq!(
        read_bytes(gr_dng("GR II", note.clone(), &[])).unwrap(),
        None
    );
    let bare = |file: Vec<u8>| {
        let s = read_bytes(file).unwrap().unwrap();
        assert_eq!(
            (s.maker, s.style.as_deref(), s.group_key()),
            (Maker::Ricoh, None, None)
        );
        assert_eq!(s.summary(), "Ricoh, no style");
    };
    bare(gr_dng(
        "RICOH GR III",
        note.clone(),
        &[ascii(TAG_ORIGINAL_RAW_FILE_NAME, "R0001.DNG")],
    ));
    bare(gr_dng("RICOH GR III", b"Adobe\0MakN".to_vec(), &[]));
    // No DNG version: not a GR's own DNG.
    bare(tiff(&[
        ascii(TAG_MAKE, "RICOH IMAGING COMPANY, LTD."),
        ascii(TAG_MODEL, "RICOH GR III"),
        (TAG_DNG_PRIVATE_DATA, BYTE, note.len() as u32, note.clone()),
    ]));
    bare(gr_dng("RICOH GR III", b"Ricoh\0\0\0\0\0".to_vec(), &[]));
    bare(gr_dng("RICOH GR III", b"RICOH\0XX\0\0".to_vec(), &[]));
}

/// The debug lines name where the note was and give each tag's type,
/// count, and bytes, and every entry in short; nothing for a file
/// not a GR's.
#[test]
fn a_gr_debug_line_gives_the_bytes_read() {
    let entries = gr_with(
        gr_entries(262),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(3, -1)]),
    );
    let file = gr_dng("RICOH GR III", gr_note(&entries), &[]);
    let lines = style_debug_stream(Cursor::new(file)).unwrap();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("style debug   RICOH GR III: DNGPrivateData RICOH II"));
    assert!(lines[0].contains(" 004f t3 n1 0601"), "{}", lines[0]);
    assert!(
        lines[0].contains(" 0247 t7 n44 000000000000ffff0000000000000080008000000000ffff"),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains(" 0079 t1 n2 0000"));
    assert!(lines[0].contains(" also 001f absent"));
    assert!(lines[1].contains(" 0005:4:1=07000000"), "{}", lines[1]);
    let other = tiff(&[ascii(TAG_MAKE, "Canon")]);
    assert!(style_debug_stream(Cursor::new(other)).unwrap().is_empty());
    let none = gr_dng("RICOH GR III", b"Adobe\0MakN".to_vec(), &[]);
    let lines = style_debug_stream(Cursor::new(none)).unwrap();
    assert!(lines[0].contains("no Ricoh or Pentax maker note; DNGPrivateData 41646f6265"));
}

/// A GR's DNG cut short anywhere, or with any byte of its note
/// changed, reads or fails; it never panics, and its debug lines
/// neither.
#[test]
fn a_damaged_gr_dng_never_panics() {
    let file = gr_dng("RICOH GR III", gr_note(&gr_entries(262)), &[]);
    for n in 0..file.len() {
        let _ = read_bytes(file[..n].to_vec());
        let _ = style_debug_stream(Cursor::new(&file[..n]));
    }
    let note_at = file.windows(8).position(|w| w == b"RICOH\0II").unwrap();
    for i in note_at..file.len() {
        for v in [0x00, 0x7f, 0x80, 0xff] {
            let mut bad = file.clone();
            bad[i] = v;
            let _ = read_bytes(bad.clone());
            let _ = style_debug_stream(Cursor::new(bad));
        }
    }
}

/// The fuzzer's ways in read what the DNG's reading does: the note's
/// bytes alone give the style the whole file gives, and bytes not a
/// note give none.
#[test]
fn a_gr_note_read_alone_reads_as_in_its_dng() {
    let entries = gr_with(
        gr_entries(267),
        RICOH_IMAGE_CONTROL_PARAMS,
        gr_params(&[(0, 2)]),
    );
    let note = gr_note(&entries);
    let file = gr_dng("RICOH GR III", note.clone(), &[]);
    let whole = camera_style_bytes(&file).unwrap().unwrap();
    assert_eq!(ricoh_style_of_note(&note).unwrap(), Some(whole.clone()));
    assert_eq!(whole.group_key().as_deref(), Some("Ricoh Negative Film"));
    assert_eq!(ricoh_style_of_note(b"Nikon\0\x02").unwrap(), None);
    assert!(ricoh_style_of_note(b"RICOH\0II\xff\xff").is_err());
}
