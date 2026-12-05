//! An export's fingerprint: everything the file it writes is made of,
//! so that under Overwrite if changed a file is passed over only when
//! its record's fingerprint is this export's and its bytes are still
//! the record's (`queue::resolve`).
//!
//! The one mistake it must never make is to say two exports are the
//! same when the files would differ: the user then takes a folder for
//! current when it is not. Saying they differ when they would not only
//! writes a file again. So whatever may change the file goes in, read
//! from what the worker was sent and what it reads, never from a list
//! kept beside them: the edit as the file's XMP carries it, the frame's
//! words and stars as `export::said_of` gave them (the label, the
//! rating, and the rest), its turn and its clock's shift, the sheet's
//! settings field by field, the source by its length and time, the
//! files the edit names by their contents (`greycard_edit_io::key`,
//! the develop key's own reading), the lens database as the develop key
//! names it, the ICC profile and the watermark's picture by their
//! bytes, and the build: a newer one may make the same edit otherwise,
//! and the file says which wrote it.
//!
//! What the fingerprint is not made of: the learned models. Their files
//! are the build's registry's, each fetched against its hash, so the
//! build stands for them; one that stood in for another, or was not
//! there, is in the export's `left_out`, and an export that left
//! anything out is recorded with no fingerprint at all.

use crate::queue::{Frame, Set};
use greycard_core::exif::Rights;
use greycard_render::export::{Output, Settings};
use greycard_render::watermark::Kind;
use std::path::Path;

/// Raise when the fingerprint is made of other things or another way,
/// so no record made the old way is taken for one made the new.
const MADE: &str = "greycard export fingerprint 2";

/// The fingerprint of `frame` exported under `set`, in hex.
pub fn of(set: &Set, frame: &Frame) -> String {
    let mut h = Fields::new();
    h.text("set", set.print.get_or_init(|| of_set(&set.settings)));
    h.text("edit", &frame.edit.to_json());
    h.flag("seed", frame.seed_blend);
    let stores = crate::stages::stores();
    for read in greycard_edit_io::key::read_in(
        &frame.edit,
        stores.looks.as_deref(),
        stores.profiles.as_deref(),
    ) {
        h.text("read", &read.name);
        h.bytes("contents", read.contents.as_ref().map_or(&[][..], |c| c));
    }
    h.text("source", &frame.source.to_string_lossy());
    h.stat(&frame.source);
    h.num("turn", u64::from(frame.turn % 4));
    h.text("shift", &frame.time_shift.to_string());
    rights(&mut h, "said", &frame.said);
    h.finish()
}

/// What every frame of a set shares: the build, the sheet's settings,
/// and the lens database.
fn of_set(settings: &Settings) -> String {
    let mut h = Fields::new();
    h.text("made", MADE);
    h.text("software", greycard_render::export::SOFTWARE);
    h.num("process", u64::from(greycard_edit::PROCESS));
    h.text(
        "lenses",
        &crate::edited_pictures::lens_database().unwrap_or_default(),
    );
    // Every field by name: a field added to the settings does not
    // build until it is said here.
    let Settings {
        format,
        quality,
        long_edge,
        space,
        embed_profile,
        sharpen,
        metadata,
        border,
        watermark,
        rights: the_rights,
        dither,
    } = settings;
    h.text("format", format.name());
    h.num("quality", u64::from(*quality));
    h.num("long edge", long_edge.map_or(0, u64::from));
    match space {
        Output::Space(space) => h.text("space", space.name()),
        Output::File(file) => {
            h.text("profile", &file.path().to_string_lossy());
            h.bytes("icc", blake3::hash(file.bytes()).as_bytes());
        }
        Output::Unusable { path, .. } => h.text("unusable", &path.to_string_lossy()),
    }
    h.flag("embed", *embed_profile);
    h.text("sharpen", sharpen.name());
    h.text("metadata", metadata.name());
    match border {
        None => h.text("border", ""),
        Some(b) => {
            h.text("border", b.color.name());
            h.text("border width", &b.width.to_bits().to_string());
        }
    }
    match watermark {
        None => h.text("mark", ""),
        Some(mark) => {
            match &mark.kind {
                Kind::Text { text, white } => {
                    h.text("mark text", text);
                    h.flag("white", *white);
                }
                Kind::Image { path } => {
                    h.text("mark image", &path.to_string_lossy());
                    let bytes = std::fs::read(path).unwrap_or_default();
                    h.bytes("mark bytes", blake3::hash(&bytes).as_bytes());
                }
            }
            h.text("position", mark.position.name());
            for (name, v) in [
                ("size", mark.size),
                ("margin", mark.margin),
                ("opacity", mark.opacity),
            ] {
                h.text(name, &v.to_bits().to_string());
            }
        }
    }
    rights(&mut h, "rights", the_rights);
    h.flag("dither", *dither);
    h.finish()
}

/// Every field of `r`, by name, as the file's EXIF and XMP take them.
fn rights(h: &mut Fields, what: &str, r: &Rights) {
    let Rights {
        author,
        copyright,
        title,
        caption,
        sublocation,
        city,
        state,
        country,
        rating,
        label,
    } = r;
    h.text(what, "");
    for (name, v) in [
        ("author", author),
        ("copyright", copyright),
        ("title", title),
        ("caption", caption),
        ("sublocation", sublocation),
        ("city", city),
        ("state", state),
        ("country", country),
        ("label", label),
    ] {
        match v {
            None => h.text(name, "\0none"),
            Some(v) => h.text(name, v),
        }
    }
    h.num("rating", rating.map_or(u64::MAX, u64::from));
}

/// Named fields hashed one after another, each name and value with its
/// length before it, so no two lists of fields hash alike.
struct Fields(blake3::Hasher);

impl Fields {
    fn new() -> Self {
        Self(blake3::Hasher::new())
    }

    fn bytes(&mut self, name: &str, value: &[u8]) {
        for part in [name.as_bytes(), value] {
            self.0.update(&(part.len() as u64).to_le_bytes());
            self.0.update(part);
        }
    }

    fn text(&mut self, name: &str, value: &str) {
        self.bytes(name, value.as_bytes());
    }

    fn num(&mut self, name: &str, value: u64) {
        self.bytes(name, &value.to_le_bytes());
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.bytes(name, &[u8::from(value)]);
    }

    /// A file's length and modification time, as the develop's caches
    /// know a source by; nothing for one that is not there.
    fn stat(&mut self, path: &Path) {
        let meta = std::fs::metadata(path).ok();
        let when = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        self.num("length", meta.map_or(u64::MAX, |m| m.len()));
        self.bytes("time", &when.to_le_bytes());
    }

    fn finish(self) -> String {
        self.0.finalize().to_hex().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::Meta;
    use greycard_edit::meta::{Flag, Label};
    use greycard_render::export::{Format, OnExists, said_of};
    use greycard_render::watermark::{Mark, Position};

    fn frame(source: &Path, meta: &Meta) -> Frame {
        Frame {
            source: source.to_path_buf(),
            edit: greycard_edit::Edit::default(),
            version: None,
            turn: 0,
            time_shift: 0,
            said: Box::new(said_of(meta)),
            seed_blend: false,
            ours: None,
            out: source.with_extension("jpg"),
            moved_from: None,
        }
    }

    fn set(settings: Settings) -> Set {
        Set::new(1, None, settings, OnExists::OverwriteIfChanged)
    }

    /// The label and the stars are written into the file's XMP, so each
    /// changes the fingerprint; a reject is not written, so it does not.
    #[test]
    fn a_label_and_stars_change_the_fingerprint_and_a_reject_does_not() {
        let dir = crate::testing::scratch_dir("print-marks");
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let s = set(Settings::default());
        let meta = Meta::default();
        let base = of(&s, &frame(&source, &meta));
        assert_eq!(of(&s, &frame(&source, &meta)), base, "made alike");
        let labeled = Meta {
            label: Label::Red,
            ..meta.clone()
        };
        assert_ne!(of(&s, &frame(&source, &labeled)), base, "the label");
        let mut rated = meta.clone();
        rated.set_rating(4);
        assert_ne!(of(&s, &frame(&source, &rated)), base, "the stars");
        let mut titled = meta.clone();
        titled.set_title("Dusk");
        assert_ne!(of(&s, &frame(&source, &titled)), base, "the title");
        let rejected = Meta {
            flag: Flag::Reject,
            ..meta.clone()
        };
        assert_eq!(said_of(&rejected), said_of(&meta), "a reject is not said");
        assert_eq!(of(&s, &frame(&source, &rejected)), base, "nor printed");
        crate::testing::remove_dir_retry(&dir);
    }

    /// The edit, the frame's turn, shift, and source, and each of the
    /// sheet's settings change the fingerprint.
    #[test]
    fn the_edit_the_frame_and_each_setting_change_the_fingerprint() {
        let dir = crate::testing::scratch_dir("print-settings");
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let meta = Meta::default();
        let plain = frame(&source, &meta);
        let d = Settings::default();
        let base = of(&set(d.clone()), &plain);
        let mut changed: Vec<(&str, String)> = Vec::new();
        let mut edited = plain.clone();
        edited.edit.light.exposure = 0.5;
        changed.push(("edit", of(&set(d.clone()), &edited)));
        let mut turned = plain.clone();
        turned.turn = 1;
        changed.push(("turn", of(&set(d.clone()), &turned)));
        let mut shifted = plain.clone();
        shifted.time_shift = 60;
        changed.push(("shift", of(&set(d.clone()), &shifted)));
        let mut seeded = plain.clone();
        seeded.seed_blend = true;
        changed.push(("seed", of(&set(d.clone()), &seeded)));
        let mark = Mark {
            kind: Kind::Text {
                text: "mine".into(),
                white: true,
            },
            position: Position::BottomRight,
            size: 0.2,
            margin: 0.02,
            opacity: 0.5,
        };
        let settings: [(&str, Settings); 11] = [
            (
                "format",
                Settings {
                    format: Format::Png,
                    ..d.clone()
                },
            ),
            (
                "quality",
                Settings {
                    quality: 80,
                    ..d.clone()
                },
            ),
            (
                "long edge",
                Settings {
                    long_edge: Some(2048),
                    ..d.clone()
                },
            ),
            (
                "space",
                Settings {
                    space: greycard_render::export::Space::DisplayP3.into(),
                    ..d.clone()
                },
            ),
            (
                "embed",
                Settings {
                    embed_profile: false,
                    ..d.clone()
                },
            ),
            (
                "sharpen",
                Settings {
                    sharpen: greycard_render::export::Sharpen::High,
                    ..d.clone()
                },
            ),
            (
                "metadata",
                Settings {
                    metadata: greycard_render::export::Metadata::None,
                    ..d.clone()
                },
            ),
            (
                "border",
                Settings {
                    border: Some(greycard_render::border::Border {
                        width: 0.02,
                        color: greycard_render::border::Color::Black,
                    }),
                    ..d.clone()
                },
            ),
            (
                "watermark",
                Settings {
                    watermark: Some(mark),
                    ..d.clone()
                },
            ),
            (
                "author",
                Settings {
                    rights: Rights {
                        author: Some("Someone".into()),
                        ..Rights::default()
                    },
                    ..d.clone()
                },
            ),
            (
                "dither",
                Settings {
                    dither: false,
                    ..d.clone()
                },
            ),
        ];
        for (what, settings) in settings {
            changed.push((what, of(&set(settings), &plain)));
        }
        let other = dir.join("IMG_0002.CR3");
        std::fs::write(&other, b"raw").unwrap();
        changed.push(("source", of(&set(d.clone()), &frame(&other, &meta))));
        std::fs::write(&source, b"raw, written again").unwrap();
        changed.push(("source's bytes", of(&set(d.clone()), &plain)));
        for (what, print) in &changed {
            assert_ne!(*print, base, "{what}");
        }
        crate::testing::remove_dir_retry(&dir);
    }

    /// A look the edit names and the watermark's picture are in the
    /// fingerprint by their contents, not their names: a look refitted
    /// under its name, or another picture saved over the mark's, is
    /// another file.
    #[test]
    fn a_named_look_and_the_mark_s_picture_are_printed_by_their_contents() {
        let dir = crate::testing::scratch_dir("print-contents");
        let looks = dir.join("looks");
        std::fs::create_dir_all(&looks).unwrap();
        crate::stages::TEST_STORES.with(|s| {
            *s.borrow_mut() = Some(greycard_edit_io::Stores {
                profiles: None,
                looks: Some(looks.clone()),
            })
        });
        let source = dir.join("IMG_0001.CR3");
        std::fs::write(&source, b"raw").unwrap();
        let mut f = frame(&source, &Meta::default());
        f.edit.look_lut.lut = greycard_edit::look::LutChoice::Named("Warm".into());
        f.edit.look_lut.strength = 1.0;
        let table = looks.join("Warm.cube");
        std::fs::write(&table, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
        let first = of(&set(Settings::default()), &f);
        std::fs::write(&table, "LUT_3D_SIZE 2\n1 0 0\n").unwrap();
        assert_ne!(of(&set(Settings::default()), &f), first, "the look");

        let png = dir.join("mark.png");
        std::fs::write(&png, b"one picture").unwrap();
        let marked = || {
            set(Settings {
                watermark: Some(Mark {
                    kind: Kind::Image { path: png.clone() },
                    position: Position::BottomRight,
                    size: 0.2,
                    margin: 0.02,
                    opacity: 1.0,
                }),
                ..Settings::default()
            })
        };
        let before = of(&marked(), &f);
        std::fs::write(&png, b"two picture").unwrap();
        assert_ne!(of(&marked(), &f), before, "the mark's picture");
        crate::stages::TEST_STORES.with(|s| *s.borrow_mut() = None);
        crate::testing::remove_dir_retry(&dir);
    }
}
