//! The location's four words (0.14.0) are the sidecar's, outside every
//! state, and a build at 0.13 drops them on a write: a file holding one
//! is written at level 11, which that build opens read-only, and one
//! with no state also stops a build before floors (0.12).

use super::*;
use crate::meta::Text;
use crate::testing::{exposed, scratch};
use crate::{Error, VERSION};

fn read(json: &str) -> Result<Sidecar> {
    Sidecar::from_json(json, &Edit::default())
}

fn floors_of(s: &Sidecar) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
    v["floors"].clone()
}

/// What a build at 0.13.0 or 0.13.1 (schema 10, no feature levels) does
/// with a file, by that build's own rules, reimplemented:
/// `Sidecar::from_value` refuses a read floor past 10 and opens a write
/// floor past it read-only, never writing it
/// (`git show v0.13.0:crates/greycard-edit/src/sidecar.rs`, lines 847 to
/// 851, and `writable`, 987 to 988).
#[derive(Debug, PartialEq)]
enum At13 {
    Refused,
    ReadOnly,
    Writes,
}

fn at_13(text: &str) -> At13 {
    const VERSION_AT_13: u32 = 10;
    let v: serde_json::Value = serde_json::from_str(text).unwrap();
    let f = v.get("floors").map(Floors::read).unwrap_or_default();
    if f.read > VERSION_AT_13 {
        At13::Refused
    } else if f.write > VERSION_AT_13 {
        At13::ReadOnly
    } else {
        At13::Writes
    }
}

/// 0.13's head check (`by_newer_build`, the same file, lines 1544 to
/// 1566): the first 256 bytes, `{`, then `"floors"`, then its object,
/// either floor past 10. A copy it says yes to is never removed, moved
/// over, or written over.
fn kept_at_13(text: &str) -> bool {
    let head = &text.as_bytes()[..text.len().min(256)];
    let head = String::from_utf8_lossy(head);
    let Some(rest) = head.trim_start().strip_prefix('{') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("\"floors\"") else {
        return false;
    };
    let (Some(close), Some(open)) = (rest.find('}'), rest.find('{')) else {
        return false;
    };
    open < close
        && serde_json::from_str::<serde_json::Value>(&rest[open..=close])
            .ok()
            .map(|v| Floors::read(&v))
            .is_some_and(|f| f.read > 10 || f.write > 10)
}

/// What a build at 0.12.0 (schema 9, before floors) does: it refuses a
/// file with any state past 9 (`git show
/// v0.12.0:crates/greycard-edit/src/migration.rs`, line 171,
/// `Error::Newer`), and reads and writes back any other, dropping what
/// its types do not know. Here: whether it refuses.
fn refused_at_12(text: &str) -> bool {
    let v: serde_json::Value = serde_json::from_str(text).unwrap();
    let past = |h: &serde_json::Value| h["version"].as_u64().unwrap_or(0) > 9;
    let line = |l: &serde_json::Value| {
        l.get("current").is_some_and(past)
            || l["history"].as_array().into_iter().flatten().any(past)
    };
    line(&v)
        || v["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|ver| line(&ver["line"]))
}

/// A sidecar 0.14.0 wrote, by that build's own code: a state, a rating,
/// and a location, saved once (`fixtures/v0.14.0/located.gcd`: the
/// v0.14.0 tag's `Sidecar::record`, `Meta::set_text` for the four, and
/// `save_unchecked_stamped` at a fixed stamp). Its write floor is 10.
const LOCATED_AT_14: &str = include_str!("../../fixtures/v0.14.0/located.gcd");

fn locate(s: &mut Sidecar) {
    for (field, text) in [
        (Text::Sublocation, "Bryggen"),
        (Text::City, "Bergen"),
        (Text::State, "Vestland"),
        (Text::Country, "Norway"),
    ] {
        s.meta.set_text(field, text);
    }
}

/// Each of the location's four words alone raises the write floor to
/// 11, with a state or without, and this build writes the file still; a
/// rating, a title, or a caption raises nothing.
#[test]
fn each_word_of_a_location_raises_the_write_floor_to_11() {
    for recorded in [false, true] {
        let mut plain = Sidecar::default();
        if recorded {
            plain.record(exposed(0.5));
        }
        plain.meta.rating = 4;
        plain.meta.set_text(Text::Title, "T");
        plain.meta.set_text(Text::Caption, "C");
        assert_eq!(floors_of(&plain)["write"], VERSION, "{recorded}");
        for field in Text::ALL.into_iter().filter(|t| t.is_place()) {
            let mut s = plain.clone();
            s.meta.set_text(field, "Bergen");
            assert_eq!(floors_of(&s)["write"], 11, "{field:?}");
            let back = read(&s.to_json()).unwrap();
            assert!(!back.read_only());
            assert_eq!(back.meta.text(field), "Bergen");
        }
    }
}

/// A word set, saved, and cleared leaves the time it was cleared, which
/// a join reads to keep it cleared against a copy that still has it:
/// 0.13 would drop that time, so it holds the floor at 11 too.
#[test]
fn a_cleared_location_keeps_its_floor_by_its_time() {
    let dir = scratch("location-cleared");
    let raw = dir.join("IMG_0001.CR3");
    let mut s = Sidecar::default();
    s.record(exposed(0.5));
    s.meta.set_text(Text::City, "Bergen");
    s.save_unchecked(&raw, Placement::Beside).unwrap();
    s.meta.set_text(Text::City, "");
    s.save_unchecked(&raw, Placement::Beside).unwrap();
    let back = Sidecar::load(&raw, &Edit::default()).unwrap().unwrap();
    assert!(back.meta.city.is_empty());
    assert!(!back.meta_at.city.is_unset());
    assert_eq!(floors_of(&back)["write"], 11);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// A sidecar as 0.14.0 wrote it reads here as it did there, writable,
/// its location whole; written again, it differs from that build's only
/// in its write floor, now 11. By 0.13's rules the old file is one it
/// writes, and so loses the location from; the file written here it
/// opens read-only, by the whole read and by the head alone.
#[test]
fn a_location_0_14_0_wrote_is_written_at_11_and_0_13_keeps_it() {
    let s = read(LOCATED_AT_14).unwrap();
    assert!(!s.read_only());
    assert_eq!(s.newer, None);
    let words = |s: &Sidecar| {
        [
            s.meta.sublocation.clone(),
            s.meta.city.clone(),
            s.meta.state.clone(),
            s.meta.country.clone(),
        ]
    };
    assert_eq!(words(&s), ["Bryggen", "Bergen", "Vestland", "Norway"]);
    assert_eq!(s.meta.rating, 3);
    assert_eq!(s.current().light.exposure, 0.5);
    assert!(!s.meta_at.city.is_unset());
    assert_eq!(
        at_13(LOCATED_AT_14),
        At13::Writes,
        "0.13 drops it from this"
    );
    assert!(!kept_at_13(LOCATED_AT_14));
    assert!(refused_at_12(LOCATED_AT_14), "a state: 0.12 refuses it");

    let text = s.to_json();
    let mut ours: serde_json::Value = serde_json::from_str(&text).unwrap();
    let theirs: serde_json::Value = serde_json::from_str(LOCATED_AT_14).unwrap();
    assert_eq!(ours["floors"], serde_json::json!({"read": 10, "write": 11}));
    ours["floors"]["write"] = 10.into();
    assert_eq!(ours, theirs, "nothing else changes");
    let back = read(&text).unwrap();
    assert_eq!(back, s);
    assert_eq!(words(&back), words(&s));
    assert_eq!(back.to_json(), text);

    assert_eq!(at_13(&text), At13::ReadOnly);
    assert!(kept_at_13(&text), "0.13 never removes or writes over it");
    let dir = scratch("location-at-13");
    let path = dir.join("frame.gcd");
    std::fs::write(&path, &text).unwrap();
    assert!(!super::by_newer_build(&path), "to this build, its own");
    greycard_core::testing::remove_dir_retry(&dir);
}

/// A build past this one's level is to this build what this build is to
/// 0.13: a file whose write floor passes ours opens read-only, its
/// location still shown.
#[test]
fn a_location_in_a_newer_build_s_file_reads_read_only() {
    let mut s = Sidecar::default();
    s.record(exposed(0.5));
    locate(&mut s);
    let mut v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
    v["floors"]["write"] = (crate::levels::KNOWN + 1).into();
    let theirs = read(&v.to_string()).unwrap();
    assert!(matches!(theirs.writable(), Err(Error::ReadOnly(_))));
    assert_eq!(theirs.meta.city, "Bergen");
}

/// A sidecar with a location and no state is one 0.12 would read and
/// write back without the location: it knows the meta, and not those
/// keys in it. So it carries the stop, a state at 10 as its history,
/// which that build refuses; this build, and every build with floors,
/// reads no history on a line with no state. One with only a rating
/// carries none, as before.
#[test]
fn a_location_with_no_state_stops_a_build_at_nine() {
    let mut rated = Sidecar::default();
    rated.meta.rating = 2;
    let plain = rated.to_json();
    assert!(!refused_at_12(&plain), "a rating alone is 0.12's to write");
    assert_eq!(at_13(&plain), At13::Writes);
    let mut s = rated.clone();
    locate(&mut s);
    let text = s.to_json();
    assert!(refused_at_12(&text), "{text}");
    assert_eq!(floors_of(&s)["write"], 11);
    assert_eq!(at_13(&text), At13::ReadOnly);
    let back = read(&text).unwrap();
    assert!(!back.read_only());
    assert!(back.history.is_empty());
    assert!(!back.lines().any(Line::recorded));
    assert_eq!(back.meta, s.meta);
    assert_eq!(back.to_json(), text);
}
