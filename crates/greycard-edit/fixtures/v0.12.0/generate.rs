//! How the sidecars beside this file were made: by greycard 0.12.0
//! itself (tag `v0.12.0`, commit 31b74f29, schema 9), through its
//! public API and its own save, as the editor saves.
//!
//! Kept as a record, not built here: it compiles against 0.12.0's
//! `greycard-edit` only. To make the files again, check the tag out on
//! its own (`git worktree add --detach <dir> v0.12.0`), copy this file
//! to `<dir>/crates/greycard-edit/examples/generate.rs`, and run
//!
//! ```text
//! cargo run --offline -p greycard-edit --example generate -- <out>
//! ```
//!
//! 0.12.0 gives a version a random id, so a run makes other version ids,
//! and other hashes in the revisions that cover them; the rest comes out
//! the same. Every name, path, host, keyword, and time in them is made
//! up. Each
//! `NAME.gcd` is what 0.12.0 wrote for a frame `NAME.RAW`; `expected.json`
//! is what 0.12.0 read back from each file: every line's states in
//! order (the current last), each with its id, its label, whether its id
//! is its predecessor's child by 0.12.0's own `state_id` (`chained`),
//! and its edit as the difference from the state before it (the first
//! from 0.12.0's default edit, which is there once, as `default`); each
//! snapshot's edit as the difference from that default; the meta and
//! the turn.

use std::path::{Path, PathBuf};

use greycard_edit::meta::{Flag, Label};
use greycard_edit::sync::{self, Stamp};
use greycard_edit::{Edit, Exported, Line, Sidecar, xmp};
use serde_json::{Map, Value, json};

const T0: u64 = 1_760_000_000;

fn stamp(host: &str, at: u64) -> Stamp {
    Stamp {
        at,
        host: host.to_string(),
    }
}

/// `patch` laid over `a`, objects key by key.
fn merge(a: &mut Value, patch: &Value) {
    match (a, patch) {
        (Value::Object(a), Value::Object(p)) => {
            for (k, v) in p {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (a, p) => *a = p.clone(),
    }
}

/// Whether everything `part` says, `whole` says too.
fn within(part: &Value, whole: &Value) -> bool {
    match (part, whole) {
        (Value::Object(p), Value::Object(w)) => p
            .iter()
            .all(|(k, v)| w.get(k).is_some_and(|wv| within(v, wv))),
        (Value::Array(p), Value::Array(w)) => {
            p.len() == w.len() && p.iter().zip(w).all(|(a, b)| within(a, b))
        }
        // An f32 written back reads as the f32 it is, not the decimal.
        (Value::Number(a), Value::Number(b)) => {
            a.as_f64().map(|v| v as f32) == b.as_f64().map(|v| v as f32)
        }
        (a, b) => a == b,
    }
}

/// `base` with `patch` laid over it, read as 0.12.0 reads an edit, and
/// checked to hold all of `patch`: a misspelled key would otherwise
/// fall away to its default unseen.
fn with(base: &Edit, patch: Value) -> Edit {
    let mut v = serde_json::to_value(base).unwrap();
    merge(&mut v, &patch);
    let edit: Edit = serde_json::from_value(v).unwrap();
    let back = serde_json::to_value(&edit).unwrap();
    assert!(within(&patch, &back), "dropped: {patch}\n{back}");
    edit
}

/// What `b` says that `a` does not, objects key by key.
fn diff(a: &Value, b: &Value) -> Option<Value> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let mut out = Map::new();
            for (k, bv) in b {
                match a.get(k) {
                    Some(av) => {
                        if let Some(d) = diff(av, bv) {
                            out.insert(k.clone(), d);
                        }
                    }
                    None => {
                        out.insert(k.clone(), bv.clone());
                    }
                }
            }
            (!out.is_empty()).then_some(Value::Object(out))
        }
        (a, b) if a == b => None,
        (_, b) => Some(b.clone()),
    }
}

fn exported(name: &str, at: u64) -> Exported {
    Exported {
        file: format!("out/{name}"),
        preset: None,
        at,
    }
}

struct Out {
    dir: PathBuf,
    expected: Map<String, Value>,
    default: Value,
}

impl Out {
    fn raw(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.RAW"))
    }

    fn save(&self, name: &str, s: &mut Sidecar, st: &Stamp) {
        s.save_in_stamped(&self.raw(name), Default::default(), st)
            .unwrap();
    }

    /// The file as 0.12.0 reads it again: what a later session starts from.
    fn reopen(&self, name: &str) -> Sidecar {
        Sidecar::load(&self.raw(name)).unwrap().unwrap()
    }

    fn line(&self, l: &Line) -> Value {
        let states: Vec<(&Edit, Option<&str>, Option<&String>, usize)> = l
            .history
            .iter()
            .map(|s| (&s.edit, s.label.as_deref(), s.id.as_ref(), s.exports.len()))
            .chain(std::iter::once((
                &l.current,
                l.current_label.as_deref(),
                l.current_id.as_ref(),
                l.current_exports.len(),
            )))
            .collect();
        let mut prev = sync::ZERO_ID.to_string();
        let mut before = self.default.clone();
        let mut out = Vec::new();
        for (edit, label, id, exports) in states {
            let edit = serde_json::to_value(edit).unwrap();
            let id = id.expect("every state saved has an id").clone();
            let state: Edit = serde_json::from_value(edit.clone()).unwrap();
            let chained = sync::state_id(&prev, &state, label) == id;
            out.push(json!({
                "id": id,
                "label": label,
                "chained": chained,
                "exports": exports,
                "edit": diff(&before, &edit),
            }));
            prev = id;
            before = edit;
        }
        let snapshots: Vec<Value> = l
            .snapshots
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "taken": s.taken,
                    "edit": diff(&self.default, &serde_json::to_value(&s.edit).unwrap()),
                })
            })
            .collect();
        json!({"states": out, "snapshots": snapshots})
    }

    /// Read back with 0.12.0 and record what it holds.
    fn record(&mut self, name: &str) {
        let s = self.reopen(name);
        let versions: Vec<Value> = s
            .versions
            .iter()
            .map(
                |v| json!({"id": v.id, "name": v.name, "made": v.made, "line": self.line(&v.line)}),
            )
            .collect();
        let entry = json!({
            "line": self.line(&s.line),
            "versions": versions,
            "meta": s.meta,
            "turn": s.turn,
            "saved": s.saved,
        });
        self.expected.insert(name.to_string(), entry);
    }
}

fn plain(o: &mut Out) {
    let mut s = Sidecar::default();
    let d = s.current.clone();
    let a = with(&d, json!({"light": {"exposure": 0.7}}));
    s.record(a.clone());
    let b = with(
        &a,
        json!({"light": {"tone": {"contrast": 1.2, "highlights": -0.4}}}),
    );
    s.record(b.clone());
    let c = with(
        &b,
        json!({"white_balance": {"mode": "custom", "temperature": 5400.0, "tint": 0.004}}),
    );
    s.record(c.clone());
    s.record_export(&c, exported("frame-0001.jpg", T0 + 40));
    o.save("plain", &mut s, &stamp("machine-a", T0 + 50));
    o.record("plain");
}

fn long(o: &mut Out) {
    let name = "long";
    let mut s = Sidecar::default();
    let mut e = s.current.clone();
    // Session one: forty steps, two undo branches, a labeled step, and
    // exports on two states.
    for i in 0..40 {
        e = with(&e, json!({"light": {"exposure": 0.05 * (i as f32 + 1.0)}}));
        if i == 12 {
            s.record_as(e.clone(), Some("Preset: Warm afternoon".into()));
        } else {
            s.record(e.clone());
        }
        if i == 20 {
            s.undo();
            s.undo();
            s.undo();
            e = with(&s.current, json!({"color": {"vibrance": 0.25}}));
            s.record(e.clone());
        }
        if i == 25 {
            s.record_export(&e, exported("frame-0002-a.jpg", T0 + 100));
        }
        if i == 30 {
            s.go_to(5);
            e = with(&s.current, json!({"detail": {"clarity": 0.3}}));
            s.record(e.clone());
        }
        if i % 9 == 0 {
            o.save(name, &mut s, &stamp("machine-a", T0 + 10 * i as u64));
        }
    }
    o.save(name, &mut s, &stamp("machine-a", T0 + 500));
    // Session two, on the file read again: past the cap, an undo left
    // standing at the end, which 0.12.0 does not keep.
    let mut s = o.reopen(name);
    let mut e = s.current.clone();
    for i in 0..45 {
        e = with(
            &e,
            json!({"color": {"saturation": 0.01 * (i as f32 + 1.0)}}),
        );
        s.record(e.clone());
    }
    s.record_export(&e, exported("frame-0002-b.tif", T0 + 900));
    s.undo();
    o.save(name, &mut s, &stamp("machine-a", T0 + 1000));
    o.record(name);
}

fn snapshots_versions(o: &mut Out) {
    let name = "versions";
    let mut s = Sidecar::default();
    let d = s.current.clone();
    let a = with(&d, json!({"light": {"exposure": -0.3}}));
    s.record(a.clone());
    s.take_snapshot("Before color", T0 + 10);
    let b = with(&a, json!({"color": {"saturation": -0.2}}));
    s.record(b.clone());
    s.take_snapshot("Muted", T0 + 20);
    s.restore_snapshot(0);
    let v2 = s.new_version(None, Some("Black and white")).unwrap();
    let line = s.line_mut(Some(&v2)).unwrap();
    let bw = with(&line.current, json!({"bw": {"enabled": true}}));
    line.record(bw.clone());
    line.take_snapshot("Mono start", T0 + 30);
    let bw2 = with(&bw, json!({"light": {"tone": {"contrast": 1.35}}}));
    line.record(bw2);
    let v3 = s.new_version_from_original(Edit::default(), None);
    let line = s.line_mut(Some(&v3)).unwrap();
    let f = with(&line.current, json!({"light": {"exposure": 1.1}}));
    line.record(f);
    s.rename_version(&v3, "Bright");
    o.save(name, &mut s, &stamp("machine-a", T0 + 40));
    let mut s = o.reopen(name);
    // A version made from another, then swapped in as the original.
    let v4 = s.new_version(Some(&v2), Some("Mono, cropped")).unwrap();
    let line = s.line_mut(Some(&v4)).unwrap();
    let c = with(
        &line.current,
        json!({"geometry": {"crop": {"x": 0.1, "y": 0.1, "w": 0.8, "h": 0.8}}}),
    );
    line.record(c);
    s.swap_with_original(&v3);
    for (i, v) in s.versions.iter_mut().enumerate() {
        v.made = T0 + 30 + i as u64;
    }
    o.save(name, &mut s, &stamp("machine-a", T0 + 60));
    o.record(name);
}

fn masks(o: &mut Out) {
    let name = "masks";
    let mut s = Sidecar::default();
    let d = s.current.clone();
    let shapes = [
        json!({"kind": "linear", "from": [0.5, 0.1], "to": [0.5, 0.6]}),
        json!({"kind": "radial", "center": [0.4, 0.45], "radius": [0.2, 0.3], "angle": 15.0, "feather": 0.4}),
        json!({"kind": "brush", "strokes": [
            {"points": [[0.1, 0.1], [0.2, 0.15], [0.3, 0.2]], "radius": 0.05, "feather": 0.5, "flow": 0.8, "op": "add"},
            {"points": [[0.2, 0.15]], "radius": 0.03, "feather": 0.2, "flow": 1.0, "op": "subtract"},
            {"points": [[0.25, 0.18], [0.26, 0.19]], "radius": 0.02, "feather": 0.0, "flow": 1.0, "op": "erase"}
        ]}),
        json!({"kind": "subject"}),
        json!({"kind": "background"}),
        json!({"kind": "sky", "picks": [{"pos": [0.5, 0.05], "positive": true}, {"pos": [0.9, 0.3], "positive": false}]}),
        json!({"kind": "landscape", "group": "water"}),
        json!({"kind": "landscape", "group": "foliage"}),
        json!({"kind": "landscape", "group": "mountain"}),
        json!({"kind": "landscape", "group": "building"}),
        json!({"kind": "object", "picks": [{"pos": [0.6, 0.6], "positive": true}], "boxes": [[[0.5, 0.5], [0.7, 0.75]]]}),
        json!({"kind": "part", "phrase": "iris of the eye", "route": "eye",
               "person": {"signature": {"kind": "made-up", "values": [0.1, -0.2, 0.3]}, "at": [0.45, 0.3]}}),
        json!({"kind": "part", "phrase": "upper body clothing", "route": "whole"}),
        json!({"kind": "luminance", "low": 0.7, "high": 1.0, "low_feather": 0.1, "high_feather": 0.0}),
        json!({"kind": "color", "hue": 55.0, "width": 30.0, "hue_feather": 30.0, "chroma": 0.03, "chroma_feather": 0.02}),
    ];
    let looks = [
        json!({"light": {"exposure": 0.5}}),
        json!({"color": {"saturation": -0.3}}),
        json!({"detail": {"clarity": 0.4}}),
        json!({"light": {"tone": {"contrast": 1.25}}, "color": {"vibrance": 0.1}}),
    ];
    let modes = ["add", "subtract", "intersect"];
    let mut e = d.clone();
    let mut adjustments = Vec::new();
    for (i, shape) in shapes.iter().enumerate() {
        let mut components =
            vec![json!({"shape": shape, "mode": "add", "invert": false, "enabled": true})];
        // A second shape on every third mask, joined each way in turn.
        if i % 3 == 0 {
            components.push(json!({
                "shape": shapes[(i + 1) % shapes.len()],
                "mode": modes[i / 3 % 3],
                "invert": i % 2 == 0,
                "enabled": i != 6,
            }));
        }
        let mut adjustment = json!({
            "id": i as u64 + 1,
            "name": format!("Mask {}", i + 1),
            "enabled": i != 4,
            "mask": {"components": components, "invert": i == 7},
            "look": looks[i % looks.len()],
        });
        // Each left out at its default, as 0.12.0 writes it.
        if i == 2 {
            adjustment["mask"]["refine"] = json!(0.5);
        }
        if i == 3 {
            adjustment["opacity"] = json!(0.6);
        }
        adjustments.push(adjustment);
        let mut v = serde_json::to_value(&e).unwrap();
        v["adjustments"] = Value::Array(adjustments.clone());
        let next: Edit = serde_json::from_value(v.clone()).unwrap();
        assert!(
            within(&v, &serde_json::to_value(&next).unwrap()),
            "mask {i}"
        );
        e = next;
        // Recorded in two steps: every state is written whole.
        if i == 7 || i + 1 == shapes.len() {
            s.record(e.clone());
        }
    }
    // A retouch of each kind.
    let mut v = serde_json::to_value(&e).unwrap();
    v["retouch"] = json!({"enabled": true, "patches": [
        {"id": 1, "method": "heal", "points": [[0.3, 0.3]], "radius": 0.02, "feather": 0.5, "opacity": 1.0, "source": [0.35, 0.3]},
        {"id": 2, "method": "clone", "points": [[0.6, 0.2], [0.62, 0.21]], "radius": 0.01, "feather": 0.3, "opacity": 0.8, "source": [0.6, 0.3]},
        {"id": 3, "method": "fill", "points": [[0.8, 0.8]], "radius": 0.04, "feather": 0.5, "opacity": 1.0, "seed": 7, "remove": true}
    ]});
    let next: Edit = serde_json::from_value(v.clone()).unwrap();
    let back = serde_json::to_value(&next).unwrap();
    assert!(within(&v, &back), "retouch: {}", back["retouch"]);
    s.record(next);
    o.save(name, &mut s, &stamp("machine-a", T0 + 70));
    o.record(name);
}

fn crop_turn(o: &mut Out) {
    let name = "turned";
    let mut s = Sidecar::default();
    let d = s.current.clone();
    let a = with(
        &d,
        json!({"geometry": {"angle": 1.5, "crop": {"x": 0.05, "y": 0.1, "w": 0.9, "h": 0.75}, "aspect": {"kind": "ratio", "w": 3.0, "h": 2.0}}}),
    );
    s.record(a.clone());
    let b = with(
        &a,
        json!({"adjustments": [{"id": 1, "name": "Mask 1", "enabled": true,
            "mask": {"components": [{"shape": {"kind": "radial", "center": [0.3, 0.4], "radius": [0.1, 0.2], "angle": 30.0, "feather": 0.5},
                "mode": "add", "invert": false, "enabled": true}], "invert": false},
            "look": {"light": {"exposure": -0.4}}}]}),
    );
    s.record(b.clone());
    s.take_snapshot("Level", T0 + 5);
    o.save(name, &mut s, &stamp("machine-a", T0 + 10));
    // Turned a quarter clockwise, on a 3:2 frame: every state turns in
    // place, the mask with it.
    let mut s = o.reopen(name);
    s.turn_by(1, Some(1.5));
    let c = with(&s.current, json!({"geometry": {"flip": true}}));
    s.record(c);
    o.save(name, &mut s, &stamp("machine-a", T0 + 20));
    // And again, to a half turn, in a later session.
    let mut s = o.reopen(name);
    s.turn_by(1, Some(1.0 / 1.5));
    let e = with(&s.current, json!({"light": {"exposure": 0.2}}));
    s.record(e);
    o.save(name, &mut s, &stamp("machine-a", T0 + 30));
    o.record(name);
}

fn meta(o: &mut Out) {
    let name = "meta";
    let mut s = Sidecar::default();
    let a = with(&s.current, json!({"light": {"exposure": 0.4}}));
    s.record(a);
    s.meta.set_rating(4);
    s.meta.flag = Flag::Pick;
    s.meta.label = Label::Green;
    s.meta.add_keyword("harbor");
    s.meta.add_keyword("dusk");
    s.meta.set_title("A boat at the quay");
    s.meta.set_caption("Made up for a test.");
    o.save(name, &mut s, &stamp("machine-a", T0 + 10));
    let mut s = o.reopen(name);
    s.meta.set_rating(5);
    s.meta.remove_keyword("dusk");
    s.meta.add_keyword("evening");
    s.meta.set_time_shift(3600);
    o.save(name, &mut s, &stamp("machine-a", T0 + 20));
    o.record(name);
}

fn foreign_xmp(o: &mut Out) {
    let name = "xmp";
    let mut s = Sidecar::default();
    s.xmp = Some(xmp::Adopted::of(
        Path::new("FRAME_0007.xmp"),
        b"<x:xmpmeta>made up</x:xmpmeta>",
    ));
    s.xmp_shared = Some(xmp::Culled {
        rating: Some(3),
        label: Some("Blue".into()),
    });
    s.lightroom.rating = Some(2);
    s.lightroom.keywords = Some(vec!["imported".into()]);
    s.meta.set_rating(3);
    s.meta.label = Label::Blue;
    s.meta.add_keyword("imported");
    let a = with(&s.current, json!({"light": {"exposure": 0.15}}));
    s.record(a);
    o.save(name, &mut s, &stamp("machine-a", T0 + 10));
    o.record(name);
}

fn joined(o: &mut Out) {
    let name = "joined";
    let mut a = Sidecar::default();
    let mut e = a.current.clone();
    for i in 0..4 {
        e = with(&e, json!({"light": {"exposure": 0.1 * (i as f32 + 1.0)}}));
        a.record(e.clone());
    }
    a.meta.set_rating(2);
    o.save(name, &mut a, &stamp("machine-a", T0 + 10));
    // The same file on a second machine, which goes its own way.
    let mut b = o.reopen(name);
    let mut a = o.reopen(name);
    let mut eb = b.current.clone();
    for i in 0..3 {
        eb = with(
            &eb,
            json!({"color": {"saturation": 0.1 * (i as f32 + 1.0)}}),
        );
        b.record(eb.clone());
    }
    b.meta.add_keyword("from-b");
    b.take_snapshot("On b", T0 + 15);
    b.advance(&stamp("machine-b", T0 + 20));
    let mut ea = a.current.clone();
    a.undo();
    for i in 0..2 {
        ea = with(&ea, json!({"detail": {"texture": 0.1 * (i as f32 + 1.0)}}));
        a.record(ea.clone());
    }
    a.meta.set_rating(4);
    a.advance(&stamp("machine-a", T0 + 30));
    let mut j = sync::join(&a, &b);
    o.save(name, &mut j, &stamp("machine-a", T0 + 40));
    // A step after the join, as the editor goes on.
    let mut j = o.reopen(name);
    let next = with(&j.current, json!({"light": {"tone": {"contrast": 1.1}}}));
    j.record(next);
    o.save(name, &mut j, &stamp("machine-a", T0 + 50));
    o.record(name);
}

fn untouched(o: &mut Out) {
    // Saved with nothing done: the file's one state is the default.
    let mut s = Sidecar::default();
    o.save("untouched", &mut s, &stamp("machine-a", T0));
    o.record("untouched");
    // Opened and rated only, its learned blend seeded as an open seeds
    // it: still nothing developed.
    let mut s = Sidecar::default();
    s.current = with(&s.current, json!({"noise": {"learned_strength": 0.62}}));
    s.meta.set_rating(1);
    o.save("rated", &mut s, &stamp("machine-a", T0 + 5));
    o.record("rated");
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("an output folder"));
    std::fs::create_dir_all(&dir).unwrap();
    let default = serde_json::to_value(Edit::default()).unwrap();
    let mut o = Out {
        dir,
        expected: Map::new(),
        default: default.clone(),
    };
    plain(&mut o);
    long(&mut o);
    snapshots_versions(&mut o);
    masks(&mut o);
    crop_turn(&mut o);
    meta(&mut o);
    foreign_xmp(&mut o);
    joined(&mut o);
    untouched(&mut o);
    let expected = json!({"tag": "v0.12.0", "schema": greycard_edit::VERSION, "default": default, "files": o.expected});
    std::fs::write(
        o.dir.join("expected.json"),
        serde_json::to_string(&expected).unwrap() + "\n",
    )
    .unwrap();
}
