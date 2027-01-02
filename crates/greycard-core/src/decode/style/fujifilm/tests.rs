use super::super::camera_style::{camera_style_bytes, read_stream};
use super::super::tests::{LONG, SLONG, UNDEFINED, canon_note, fuji_note, ifd_bytes, short};
use super::*;

fn slong(tag: u16, v: i32) -> (u16, u16, u32, Vec<u8>) {
    (tag, SLONG, 1, v.to_le_bytes().to_vec())
}

fn fuji(entries: &[(u16, u16, u32, Vec<u8>)]) -> CameraStyle {
    fujifilm_from_note(&fuji_note(entries), false).unwrap()
}

#[test]
fn fujifilm_reala_ace_dr100_is_fixed() {
    let s = fuji(&[
        short(FUJI_COLOR, 0),
        slong(FUJI_SHADOW_TONE, 0),
        slong(FUJI_HIGHLIGHT_TONE, 0),
        short(FUJI_FILM_MODE, 2816),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
    ]);
    assert_eq!(s.maker, Maker::Fujifilm);
    assert_eq!(s.style.as_deref(), Some("Reala Ace"));
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::known("Dynamic Range", false),
            Adaptive::known("D-Range Priority", false),
        ]
    );
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
    assert_eq!(s.peripheral_correction, None);
}

#[test]
fn fujifilm_dr_it_cannot_decide_is_not_fixed() {
    for setting in [None, Some(32768), Some(2), Some(1)] {
        let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
        if let Some(v) = setting {
            entries.push(short(FUJI_DYNAMIC_RANGE_SETTING, v));
        }
        let s = fuji(&entries);
        assert_eq!(
            s.adaptive[0],
            Adaptive::unknown("Dynamic Range"),
            "{setting:?}"
        );
        assert!(!s.is_fixed(), "{setting:?}");
    }
    for wide in [512, 513] {
        let s = fuji(&[
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, wide),
        ]);
        assert_eq!(s.adaptive[0], Adaptive::known("Dynamic Range", true));
    }
    let standard = fuji(&[
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert!(standard.is_fixed());
}

#[test]
fn fujifilm_d_range_priority_gets_its_own_group_and_lift() {
    // Real X-H2 RAFs with D-Range Priority on omit 0x1402/0x1403/0x140b
    // and write 0x1443 plus 0x1444 (Fixed) or 0x1445 (Auto).
    for (mode, level_tag, level_val, expected_group, expected_lift) in [
        (
            0,
            FUJI_D_RANGE_PRIORITY_AUTO,
            1,
            "Fujifilm Reala Ace D-Range Priority Weak",
            1.0,
        ),
        (
            0,
            FUJI_D_RANGE_PRIORITY_AUTO,
            2,
            "Fujifilm Reala Ace D-Range Priority Strong",
            2.0,
        ),
        (
            1,
            FUJI_D_RANGE_PRIORITY_FIXED,
            1,
            "Fujifilm Reala Ace D-Range Priority Weak",
            1.0,
        ),
        (
            1,
            FUJI_D_RANGE_PRIORITY_FIXED,
            2,
            "Fujifilm Reala Ace D-Range Priority Strong",
            2.0,
        ),
    ] {
        let entries = [
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_D_RANGE_PRIORITY, mode),
            short(level_tag, level_val),
        ];
        let s = fuji(&entries);
        assert!(s.is_fixed(), "mode={mode} level={level_val}");
        assert_eq!(s.group_key().as_deref(), Some(expected_group));
        assert_eq!(
            fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(),
            Some(expected_lift)
        );
    }

    // 0x1443 wins when present even if 0x1402/0x1403 are also present.
    let both = [
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
        short(FUJI_D_RANGE_PRIORITY, 1),
        short(FUJI_D_RANGE_PRIORITY_FIXED, 2),
    ];
    let s = fuji(&both);
    assert!(s.is_fixed());
    assert_eq!(
        s.group_key().as_deref(),
        Some("Fujifilm Reala Ace D-Range Priority Strong")
    );
    assert_eq!(fujifilm_lift_of_note(&fuji_note(&both)).unwrap(), Some(2.0));

    // Unknown mode, missing level tag, or unknown level is not read
    // as a Priority level: no lift, and the frame is as it was
    // before, with no Dynamic Range tags to group it by.
    for (bad, drp) in [
        (
            vec![short(FUJI_D_RANGE_PRIORITY, 5)],
            Adaptive::unknown("D-Range Priority"),
        ),
        (
            vec![short(FUJI_D_RANGE_PRIORITY, 0)],
            Adaptive::known("D-Range Priority", true),
        ),
        (
            vec![short(FUJI_D_RANGE_PRIORITY, 1)],
            Adaptive::known("D-Range Priority", true),
        ),
        (
            vec![
                short(FUJI_D_RANGE_PRIORITY, 1),
                short(FUJI_D_RANGE_PRIORITY_FIXED, 3),
            ],
            Adaptive::known("D-Range Priority", true),
        ),
        // Wrong level tag for the mode (Auto reading Fixed).
        (
            vec![
                short(FUJI_D_RANGE_PRIORITY, 0),
                short(FUJI_D_RANGE_PRIORITY_FIXED, 1),
            ],
            Adaptive::known("D-Range Priority", true),
        ),
    ] {
        let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
        entries.extend(bad);
        let s = fuji(&entries);
        assert!(!s.is_fixed());
        assert_eq!(s.group_key(), None);
        assert_eq!(s.adaptive, vec![Adaptive::unknown("Dynamic Range"), drp]);
        assert_eq!(fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(), None);
    }
}

/// A value of D-Range Priority we do not know reads the plain
/// Dynamic Range tags, lift and adaptive alike, as before the
/// reader knew the Priority tags.
#[test]
fn an_unknown_d_range_priority_falls_back_to_the_dynamic_range_tags() {
    for (percent, lift) in [(200, Some(1.0)), (100, Some(0.0))] {
        let base = [
            short(FUJI_FILM_MODE, 0xb00),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, percent),
        ];
        for (extra, expected) in [
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 5)],
                Adaptive::unknown("D-Range Priority"),
            ),
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 0)],
                Adaptive::known("D-Range Priority", true),
            ),
            (
                vec![short(FUJI_D_RANGE_PRIORITY, 1)],
                Adaptive::known("D-Range Priority", true),
            ),
            (
                vec![
                    short(FUJI_D_RANGE_PRIORITY, 1),
                    short(FUJI_D_RANGE_PRIORITY_FIXED, 3),
                ],
                Adaptive::known("D-Range Priority", true),
            ),
        ] {
            let mut entries = base.to_vec();
            entries.extend(extra);
            let s = fuji(&entries);
            assert_eq!(
                s.adaptive[0],
                Adaptive::known("Dynamic Range", percent == 200)
            );
            assert_eq!(s.adaptive[1], expected);
            assert!(!s.is_fixed());
            assert_eq!(fujifilm_lift_of_note(&fuji_note(&entries)).unwrap(), lift);
        }
    }
}

/// A frame without the Priority tags is read as it was before them:
/// the same adaptive tags and the same camera-match group key.
#[test]
fn a_fujifilm_frame_without_d_range_priority_keeps_its_group_key() {
    let dr100 = fuji(&[
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
    ]);
    assert_eq!(dr100.group_key().as_deref(), Some("Fujifilm Reala Ace"));
    assert_eq!(
        dr100.adaptive,
        vec![
            Adaptive::known("Dynamic Range", false),
            Adaptive::known("D-Range Priority", false),
        ]
    );
    let standard = fuji(&[
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert_eq!(standard.group_key().as_deref(), Some("Fujifilm Reala Ace"));
    let dr200 = fuji(&[
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
    ]);
    assert_eq!(dr200.group_key().as_deref(), Some("Fujifilm Reala Ace"));
    assert!(!dr200.is_fixed());
}

#[test]
fn fujifilm_dr400_and_auto_are_adaptive() {
    let dr400 = fuji(&[
        short(FUJI_FILM_MODE, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
    ]);
    assert_eq!(dr400.style.as_deref(), Some("Provia"));
    assert!(dr400.adaptive[0].on);
    assert!(!dr400.is_fixed());
    assert_eq!(dr400.group_key().as_deref(), Some("Fujifilm Provia"));

    let auto = fuji(&[
        short(FUJI_FILM_MODE, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 0),
    ]);
    assert!(auto.adaptive[0].on);
    assert!(!auto.is_fixed());
    assert_eq!(auto.group_key().as_deref(), Some("Fujifilm Provia"));

    for chosen in [200, 400, 300] {
        let auto_lifted = fuji(&[
            short(FUJI_FILM_MODE, 0),
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, chosen),
        ]);
        assert_eq!(
            auto_lifted.adaptive[0],
            Adaptive::known("Dynamic Range", true),
            "chosen={chosen}"
        );
        assert!(!auto_lifted.is_fixed(), "chosen={chosen}");
        assert_eq!(
            auto_lifted.group_key().as_deref(),
            Some("Fujifilm Provia"),
            "chosen={chosen}"
        );
    }
}

#[test]
fn fujifilm_dr_auto_at_100_is_fixed() {
    let s = fuji(&[
        short(FUJI_FILM_MODE, 0xb00),
        short(FUJI_DYNAMIC_RANGE_SETTING, 0),
        short(FUJI_AUTO_DYNAMIC_RANGE, 100),
    ]);
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::known("Dynamic Range", false),
            Adaptive::known("D-Range Priority", false),
        ]
    );
    assert!(s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
}

#[test]
fn fujifilm_tones_are_listed_only_when_moved() {
    let s = fuji(&[
        short(FUJI_FILM_MODE, 0x600),
        slong(FUJI_HIGHLIGHT_TONE, -16),
        slong(FUJI_SHADOW_TONE, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert_eq!(s.style.as_deref(), Some("Classic Chrome"));
    assert_eq!(
        s.adaptive,
        vec![
            Adaptive::known("Dynamic Range", false),
            Adaptive::known("D-Range Priority", false),
            Adaptive::known("Highlight Tone", true),
        ]
    );
    assert!(!s.is_fixed());
}

#[test]
fn fujifilm_color_and_chrome_effects_mark_not_fixed() {
    // Color = 0, Color Chrome Effect = 0, Color Chrome FX Blue = 0
    // (or absent on older bodies) leave a color simulation fixed.
    let neutral = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0),
        slong(FUJI_COLOR_CHROME_EFFECT, 0),
        slong(FUJI_COLOR_CHROME_FX_BLUE, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert!(neutral.is_fixed());
    assert_eq!(neutral.group_key().as_deref(), Some("Fujifilm Astia"));

    // Nonzero Color on a color simulation (verified across X-Pro1,
    // X-Pro2, and X-H2: +1, +2, +3, -3) marks it not fixed while
    // keeping its group key.
    for code in [0x80, 0x100, 0xc0, 0x400] {
        let s = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, code),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert!(!s.is_fixed(), "color={code:#x}");
        assert_eq!(s.group_key().as_deref(), Some("Fujifilm Astia"));
        assert!(s.adaptive.contains(&Adaptive::known("Color", true)));
    }

    // Color Chrome Effect (Weak=32, Strong=64, or unknown nonzero)
    // and Color Chrome FX Blue mark not fixed while keeping the group.
    for (tag, name) in [
        (FUJI_COLOR_CHROME_EFFECT, "Color Chrome Effect"),
        (FUJI_COLOR_CHROME_FX_BLUE, "Color Chrome FX Blue"),
    ] {
        for val in [32, 64, 96] {
            let s = fuji(&[
                short(FUJI_FILM_MODE, 0xb00),
                slong(tag, val),
                short(FUJI_DYNAMIC_RANGE_SETTING, 256),
            ]);
            assert!(!s.is_fixed(), "{name}={val}");
            assert_eq!(s.group_key().as_deref(), Some("Fujifilm Reala Ace"));
            assert!(s.adaptive.contains(&Adaptive::known(name, true)));
        }
    }

    // D-Range Priority frames with Color or Color Chrome on are not
    // fixed either, keeping their D-Range Priority group key.
    let drp = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0x100),
        slong(FUJI_COLOR_CHROME_EFFECT, 32),
        short(FUJI_D_RANGE_PRIORITY, 1),
        short(FUJI_D_RANGE_PRIORITY_FIXED, 1),
    ]);
    assert!(!drp.is_fixed());
    assert_eq!(
        drp.group_key().as_deref(),
        Some("Fujifilm Astia D-Range Priority Weak")
    );
    assert_eq!(drp.recipe, None);
}

/// A white balance shift is in the camera's JPEG and, unless the
/// body is one of [`FUJI_SHIFT_IN_RAW`], taken as not in the raw's
/// as-shot gains: the frame is not fixed, stays in its simulation's
/// group, and its recipe is named with the shift. On a body of the
/// list the shift is not read.
#[test]
fn fujifilm_white_balance_shift_is_of_the_look_unless_the_raw_is_known_to_carry_it() {
    let entries = |r: i32, b: i32| {
        let bytes = [r.to_le_bytes(), b.to_le_bytes()].concat();
        vec![
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0),
            (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, bytes),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]
    };
    let shifted = |r, b| fujifilm_from_note(&fuji_note(&entries(r, b)), true).unwrap();
    let none = shifted(0, 0);
    assert!(none.is_fixed());
    assert_eq!(none.recipe, None);

    let s = shifted(100, -40);
    assert!(!s.is_fixed());
    assert_eq!(s.group_key().as_deref(), Some("Fujifilm Astia"));
    assert_eq!(s.recipe.as_deref(), Some("WB R+5 B-2"));
    assert_ne!(shifted(100, 0).recipe, shifted(60, 0).recipe);

    // Not a whole step: not known, so of no group and no recipe.
    let odd = shifted(7, 0);
    assert_eq!(odd.group_key(), None);
    assert_eq!(odd.recipe, None);

    // The body is read from the RAF's header: an X-H2's raw carries
    // the shift; a GFX 50R's does not, and neither is a body nobody
    // has measured taken to (the helper's GFX100S II, and an X-H2S,
    // which is not the X-H2).
    let unmeasured = fuji_raf(&entries(100, -40));
    let body = |name: &[u8]| {
        let mut raf = unmeasured.clone();
        raf[RAF_MODEL].fill(0);
        raf[28..28 + name.len()].copy_from_slice(name);
        camera_style_bytes(&raf).unwrap().unwrap()
    };
    for name in [&b"X-H2"[..], b"GFX100RF"] {
        assert!(body(name).is_fixed());
        assert_eq!(body(name).recipe, None);
    }
    for name in [&b"GFX 50R"[..], b"GFX100S II", b"X-H2S"] {
        assert!(!body(name).is_fixed());
        assert!(body(name).recipe.is_some());
    }
}

#[test]
fn fujifilm_settings_say_what_was_moved() {
    let shift = |red: i32, blue: i32| {
        let v = [red.to_le_bytes(), blue.to_le_bytes()].concat();
        (FUJI_WHITE_BALANCE_SHIFT, SLONG, 2, v)
    };
    let base = |more: Vec<(u16, u16, u32, Vec<u8>)>| {
        let mut entries = vec![short(FUJI_FILM_MODE, 0x600)];
        entries.extend(more);
        entries.sort_by_key(|e| e.0);
        fuji(&entries)
    };
    // An X-T5's, as the camera wrote it: DR400 pools into the same
    // recipe without DR400 or Grain, while `settings` shows all of them.
    let xt5 = base(vec![
        short(FUJI_COLOR, 0x100),
        shift(40, -100),
        slong(FUJI_SHADOW_TONE, 16),
        slong(FUJI_HIGHLIGHT_TONE, 32),
        slong(FUJI_GRAIN_ROUGHNESS, 32),
        slong(FUJI_COLOR_CHROME_EFFECT, 64),
        slong(FUJI_GRAIN_SIZE, 16),
        slong(FUJI_COLOR_CHROME_FX_BLUE, 32),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
    ]);
    assert_eq!(xt5.style.as_deref(), Some("Classic Chrome"));
    assert_eq!(
        xt5.recipe.as_deref(),
        Some("Color +2, Chrome Strong, Chrome Blue Weak, Highlight -2, Shadow -1")
    );
    assert_eq!(
        xt5.settings.as_deref(),
        Some(
            "DR400, Color +2, Chrome Strong, Chrome Blue Weak, Highlight -2, Shadow -1, \
             Grain Weak Small, WB R+2 B-5"
        )
    );

    // All neutral says nothing.
    let neutral = base(vec![
        short(FUJI_COLOR, 0),
        shift(0, 0),
        slong(FUJI_GRAIN_ROUGHNESS, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
    ]);
    assert_eq!(neutral.settings, None);

    // Auto says the range it chose.
    let auto = base(vec![
        short(FUJI_DYNAMIC_RANGE_SETTING, 0),
        short(FUJI_AUTO_DYNAMIC_RANGE, 200),
    ]);
    assert_eq!(auto.settings.as_deref(), Some("DR200"));

    // One side shifted, one side; a value not known is left out and
    // the rest said, where a recipe would be none.
    let odd = base(vec![
        short(FUJI_COLOR, 0x7777),
        shift(0, 60),
        slong(FUJI_SHADOW_TONE, 8),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert_eq!(odd.recipe, None);
    assert_eq!(odd.settings.as_deref(), Some("Shadow -0.5, WB B+3"));
    assert_eq!(base(vec![shift(7, 0)]).settings, None);
    assert_eq!(base(vec![shift(400, 0)]).settings, None);
}

#[test]
fn fujifilm_recipe_formats_known_dr100_tweaks() {
    // Neutral DR100 has no recipe.
    let neutral = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0),
        slong(FUJI_COLOR_CHROME_EFFECT, 0),
        slong(FUJI_COLOR_CHROME_FX_BLUE, 0),
        slong(FUJI_HIGHLIGHT_TONE, 0),
        slong(FUJI_SHADOW_TONE, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 0),
        short(FUJI_AUTO_DYNAMIC_RANGE, 100),
    ]);
    assert!(neutral.is_fixed());
    assert_eq!(neutral.recipe, None);

    // Full X-H2 everyday recipe at DR100.
    let xh2 = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0x100),
        slong(FUJI_COLOR_CHROME_EFFECT, 32),
        slong(FUJI_COLOR_CHROME_FX_BLUE, 32),
        slong(FUJI_HIGHLIGHT_TONE, 8),
        slong(FUJI_SHADOW_TONE, 8),
        short(FUJI_DYNAMIC_RANGE_SETTING, 0),
        short(FUJI_AUTO_DYNAMIC_RANGE, 100),
    ]);
    assert!(!xh2.is_fixed());
    assert_eq!(
        xh2.recipe.as_deref(),
        Some("Color +2, Chrome Weak, Chrome Blue Weak, Highlight -0.5, Shadow -0.5")
    );

    // X-Pro2 recipe (no Color Chrome tags) at Manual DR100.
    let xpro2 = fuji(&[
        short(FUJI_FILM_MODE, 0x200),
        short(FUJI_COLOR, 0x100),
        slong(FUJI_HIGHLIGHT_TONE, 16),
        slong(FUJI_SHADOW_TONE, -16),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 100),
    ]);
    assert_eq!(
        xpro2.recipe.as_deref(),
        Some("Color +2, Highlight -1, Shadow +1")
    );

    // Negative Color codes match exiv2/ExifTool (-2 = 0x400, -3 = 0x4c0,
    // -4 = 0x4e0), while older bodies' plain Low (0x200) gets no recipe.
    for (code, expected) in [
        (0x0180, Some("Color -1")),
        (0x0400, Some("Color -2")),
        (0x04c0, Some("Color -3")),
        (0x04e0, Some("Color -4")),
        (0x0200, None),
    ] {
        let s = fuji(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, code),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256),
        ]);
        assert!(!s.is_fixed(), "color={code:#x}");
        assert_eq!(s.recipe.as_deref(), expected, "color={code:#x}");
    }

    // Monochrome with Highlight/Shadow tweaks ignores Color (it names Acros).
    let mono = fuji(&[
        short(FUJI_COLOR, 0x501),
        slong(FUJI_HIGHLIGHT_TONE, -16),
        slong(FUJI_SHADOW_TONE, 16),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert_eq!(mono.recipe.as_deref(), Some("Highlight +1, Shadow -1"));

    // Lifted DR200 and DR400 frames (Manual or DR Auto -> 200/400) get
    // the same canonical recipe string as DR100 (no DR prefix) while
    // keeping Dynamic Range marked adaptive.
    for dr_entries in [
        vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 200),
        ],
        vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
        ],
        vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 200),
        ],
        vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 400),
        ],
    ] {
        let mut entries = vec![
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x100),
            slong(FUJI_HIGHLIGHT_TONE, 8),
        ];
        entries.extend(dr_entries);
        let s = fuji(&entries);
        assert!(!s.is_fixed());
        assert!(s.adaptive.contains(&Adaptive::known("Dynamic Range", true)));
        assert_eq!(s.recipe.as_deref(), Some("Color +2, Highlight -0.5"));
    }

    // Neutral DR200/DR400 frames (all tweaks 0) keep recipe = None.
    let neutral_dr400 = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0),
        short(FUJI_DYNAMIC_RANGE_SETTING, 1),
        short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
    ]);
    assert!(!neutral_dr400.is_fixed());
    assert_eq!(neutral_dr400.recipe, None);

    // DR400 with a look-side WB shift includes the shift in the recipe.
    let shifted_dr400 = fujifilm_from_note(
        &fuji_note(&[
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x100),
            (
                FUJI_WHITE_BALANCE_SHIFT,
                SLONG,
                2,
                [60i32.to_le_bytes(), (-40i32).to_le_bytes()].concat(),
            ),
            short(FUJI_DYNAMIC_RANGE_SETTING, 1),
            short(FUJI_DEVELOPMENT_DYNAMIC_RANGE, 400),
        ]),
        true,
    )
    .unwrap();
    assert!(!shifted_dr400.is_fixed());
    assert_eq!(
        shifted_dr400.recipe.as_deref(),
        Some("Color +2, WB R+3 B-2")
    );

    // Wide modes (512, 513) and DR Auto without a known AutoDynamicRange
    // never get a recipe.
    for bad_dr in [
        vec![short(FUJI_DYNAMIC_RANGE_SETTING, 512)],
        vec![short(FUJI_DYNAMIC_RANGE_SETTING, 513)],
        vec![short(FUJI_DYNAMIC_RANGE_SETTING, 0)],
        vec![
            short(FUJI_DYNAMIC_RANGE_SETTING, 0),
            short(FUJI_AUTO_DYNAMIC_RANGE, 300),
        ],
    ] {
        let mut entries = vec![
            short(FUJI_FILM_MODE, 0x120),
            short(FUJI_COLOR, 0x100),
            slong(FUJI_HIGHLIGHT_TONE, 8),
        ];
        entries.extend(bad_dr);
        assert_eq!(fuji(&entries).recipe, None);
    }

    // Unknown nonzero code fails safe to None.
    let unknown = fuji(&[
        short(FUJI_FILM_MODE, 0x120),
        short(FUJI_COLOR, 0x999),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert!(!unknown.is_fixed());
    assert_eq!(unknown.recipe, None);
}

#[test]
fn fujifilm_monochrome_comes_from_color() {
    let s = fuji(&[
        short(FUJI_COLOR, 0x501),
        short(FUJI_DYNAMIC_RANGE_SETTING, 256),
    ]);
    assert_eq!(s.style.as_deref(), Some("Acros + R Filter"));
    assert!(s.is_fixed());
    // Canon's Monochrome is another group.
    assert_eq!(
        fuji(&[
            short(FUJI_COLOR, 0x300),
            short(FUJI_DYNAMIC_RANGE_SETTING, 256)
        ])
        .group_key()
        .as_deref(),
        Some("Fujifilm Monochrome")
    );
    assert_eq!(
        canon_note(0x86, 3, 0, 0, None).group_key().as_deref(),
        Some("Canon Monochrome")
    );
    let unknown = fuji(&[short(FUJI_FILM_MODE, 0xc00)]);
    assert_eq!(unknown.style.as_deref(), Some("Unknown (3072)"));
    assert_eq!(unknown.group_key(), None);
}

/// A camera JPEG's head holding `note` as its EXIF's maker note:
/// IFD0 at 8 with one entry, the ExifIFD pointer, and the Exif IFD
/// right after it.
fn fuji_jpeg(note: Vec<u8>) -> Vec<u8> {
    let exif_at = 8 + 2 + 12 + 4;
    let mut body = b"II*\0".to_vec();
    body.extend_from_slice(&8u32.to_le_bytes());
    body.extend(ifd_bytes(
        8,
        &[(
            TAG_EXIF_IFD,
            LONG,
            1,
            (exif_at as u32).to_le_bytes().to_vec(),
        )],
    ));
    body.extend(ifd_bytes(
        exif_at,
        &[(TAG_MAKER_NOTE, UNDEFINED, note.len() as u32, note)],
    ));
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend(body);
    let mut jpeg = vec![0xff, 0xd8];
    // An APP0 first, as a camera writes one.
    jpeg.extend_from_slice(&[0xff, 0xe0, 0x00, 0x04, 0x00, 0x00]);
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    jpeg.extend(app1);
    jpeg.extend_from_slice(&[0xff, 0xda, 0x00, 0x02]);
    jpeg
}

/// A RAF's head, scrubbed: the magic and a model in the header,
/// the JPEG's offset and length at 84 and 88, and the JPEG of
/// [`fuji_jpeg`] after it; no sensor data.
pub(crate) fn fuji_raf(entries: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let jpeg = fuji_jpeg(fuji_note(entries));
    let mut raf = vec![0u8; 160];
    raf[..16].copy_from_slice(RAF_MAGIC);
    raf[28..38].copy_from_slice(b"GFX100S II");
    raf[84..88].copy_from_slice(&160u32.to_be_bytes());
    raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
    raf.extend(jpeg);
    raf
}

/// The tags of a frame at a Dynamic Range setting, as exiv2 names
/// them: DynamicRangeSetting, DevelopmentDynamicRange and
/// AutoDynamicRange, each left out at `None`.
pub(crate) fn fuji_dr(
    setting: Option<u16>,
    development: Option<u16>,
    auto: Option<u16>,
) -> Vec<(u16, u16, u32, Vec<u8>)> {
    let mut entries = vec![short(FUJI_FILM_MODE, 0xb00)];
    for (tag, v) in [
        (FUJI_DYNAMIC_RANGE_SETTING, setting),
        (FUJI_DEVELOPMENT_DYNAMIC_RANGE, development),
        (FUJI_AUTO_DYNAMIC_RANGE, auto),
    ] {
        if let Some(v) = v {
            entries.push(short(tag, v));
        }
    }
    entries
}

#[test]
fn fujifilm_note_is_found_through_the_jpeg_exif() {
    let jpeg = fuji_jpeg(fuji_note(&[short(FUJI_FILM_MODE, 0xb00)]));
    let s = fujifilm_from_jpeg(&jpeg, false).unwrap();
    assert_eq!(s.style.as_deref(), Some("Reala Ace"));
}

/// The stops each Dynamic Range setting says the raw was exposed
/// under: the percentage the camera applied, by the tag the setting
/// puts it in, and none where no tag says it.
#[test]
fn fujifilm_lift_is_the_dr_the_camera_applied() {
    let lift = |setting, development, auto| {
        fujifilm_lift_of_note(&fuji_note(&fuji_dr(setting, development, auto))).unwrap()
    };
    // Manual: DevelopmentDynamicRange.
    assert_eq!(lift(Some(1), Some(100), None), Some(0.0));
    assert_eq!(lift(Some(1), Some(200), None), Some(1.0));
    assert_eq!(lift(Some(1), Some(400), None), Some(2.0));
    // Manual's percentage and not Auto's, should both be there.
    assert_eq!(lift(Some(1), Some(400), Some(100)), Some(2.0));
    // A body that writes only the result.
    assert_eq!(lift(None, Some(200), None), Some(1.0));
    // Auto: what the camera chose.
    assert_eq!(lift(Some(0), None, Some(400)), Some(2.0));
    assert_eq!(lift(Some(0), Some(100), Some(200)), Some(1.0));
    assert_eq!(lift(Some(0), Some(100), Some(100)), Some(0.0));
    assert_eq!(lift(Some(0), Some(400), None), None);
    // Standard is DR100.
    assert_eq!(lift(Some(256), None, None), Some(0.0));
    // No amount: the wide modes, the film simulation mode, a code
    // or a percentage the reader cannot name, no tag at all.
    for setting in [512, 513, 32768, 2] {
        assert_eq!(lift(Some(setting), Some(400), Some(400)), None, "{setting}");
    }
    assert_eq!(lift(Some(1), Some(300), None), None);
    assert_eq!(lift(Some(1), None, None), None);
    assert_eq!(lift(None, None, None), None);
    assert_eq!(fujifilm_lift_of_note(b"NOTFUJI\0\0\0\0\0").unwrap(), None);
}

/// The lift read from a RAF's head, as the decoder and the probe
/// read it; nothing for a file that is not a RAF.
#[test]
fn a_rafs_head_says_its_lift() {
    let at = |entries: &[(u16, u16, u32, Vec<u8>)]| {
        exposure_lift_stream(Cursor::new(fuji_raf(entries))).unwrap()
    };
    assert_eq!(at(&fuji_dr(Some(1), Some(400), None)), Some(2.0));
    assert_eq!(at(&fuji_dr(Some(1), Some(200), None)), Some(1.0));
    assert_eq!(at(&fuji_dr(Some(1), Some(100), None)), Some(0.0));
    assert_eq!(at(&fuji_dr(Some(0), None, Some(400))), Some(2.0));
    assert_eq!(at(&fuji_dr(Some(32768), None, None)), None);
    // The style reads the same head.
    let style = read_stream(Cursor::new(fuji_raf(&fuji_dr(Some(1), Some(400), None))))
        .unwrap()
        .unwrap();
    assert_eq!(style.adaptive[0], Adaptive::known("Dynamic Range", true));
    assert_eq!(
        exposure_lift_stream(Cursor::new(b"II*\0\x08\0\0\0")).unwrap(),
        None
    );
    assert_eq!(exposure_lift_stream(Cursor::new(b"")).unwrap(), None);
}

#[test]
fn a_jpeg_without_exif_gives_no_style() {
    let s = fujifilm_from_jpeg(&[0xff, 0xd8, 0xff, 0xda, 0x00, 0x02], false).unwrap();
    assert_eq!(s, CameraStyle::bare(Maker::Fujifilm));
}
