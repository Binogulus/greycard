use super::*;
use anyhow::Result;
use greycard_core::decode::RawMetadata;
use greycard_core::output::{OnExists, Resolved};

use super::super::file::{Origin, encode, write};
use super::super::format::Format;
use super::super::rendering::{Pixels, Rendered};
use super::super::settings::Settings;
use super::super::tests::scratch;

/// What `encode` gives is the file on the disk once landed, byte for
/// byte, in every format, with its metadata in.
#[test]
fn what_is_encoded_is_the_file_landed() {
    let (w, h) = (9u32, 5u32);
    let eight: Vec<u8> = (0..w * h * 3).map(|i| (i * 7) as u8).collect();
    let sixteen: Vec<u16> = (0..w * h * 3).map(|i| (i * 1_009) as u16).collect();
    let metadata = RawMetadata {
        exif: Default::default(),
        model: "EOS R6m2".into(),
        make: "Canon".into(),
        lens: None,
        unique_image_id: None,
        rating: None,
    };
    let dir = scratch("seen");
    for format in [
        Format::Jpeg,
        Format::Png,
        Format::Tiff,
        Format::Tiff8,
        Format::WebP,
    ] {
        let pixels = match format {
            Format::Tiff => Pixels::Sixteen(sixteen.clone()),
            _ => Pixels::Eight(eight.clone()),
        };
        let rendered = Rendered {
            width: w,
            height: h,
            pixels,
            picture: None,
        };
        let settings = Settings {
            format,
            ..Settings::default()
        };
        let path = dir.join(format!("seen.{}", format.extension()));
        let seen = encode(&rendered, &settings, Some(&metadata), &Origin::default()).unwrap();
        land(&path, &seen, Onto::Any).unwrap();
        assert!(!seen.is_empty(), "{}", format.name());
        assert!(std::fs::read(&path).unwrap() == seen, "{}", format.name());
    }
}

/// A small grey-ramp JPEG exported to `path`.
fn export_small(path: &Path) -> Result<()> {
    let rendered = Rendered {
        width: 4,
        height: 2,
        pixels: Pixels::Eight((0..24).map(|i| i * 9).collect()),
        picture: None,
    };
    write(
        &rendered,
        &Settings::default(),
        path,
        None,
        &Origin::default(),
    )
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// An export over an older one never writes into the older file: a
/// second name of it (a hard link) still reads the old bytes whole
/// after, so a write cut short could not have cut it. No temporary
/// file is left.
#[test]
fn an_export_replaces_the_file_there_whole() {
    let dir = scratch("lands-whole");
    let (path, old) = (dir.join("a.jpg"), dir.join("old.jpg"));
    std::fs::write(&path, b"the export before").unwrap();
    std::fs::hard_link(&path, &old).unwrap();
    export_small(&path).unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), b"the export before");
    image::open(&path).unwrap();
    assert_eq!(names_in(&dir), ["a.jpg", "old.jpg"]);
    crate::testing::remove_dir_retry(&dir);
}

/// A file that came to the name first stays, where the export may
/// replace nothing and where what it may replace is no longer there;
/// and no temporary file is left. One it may replace is replaced, and
/// a name let go meanwhile is taken.
#[test]
fn a_file_that_came_first_is_not_landed_on() {
    let dir = scratch("lands-second");
    let path = dir.join("a.jpg");
    std::fs::write(&path, b"theirs").unwrap();
    for onto in [Onto::Nothing, Onto::If(&|| false)] {
        let e = land(&path, b"ours", onto).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert_eq!(names_in(&dir), ["a.jpg"]);
    }
    land(&path, b"ours", Onto::If(&|| true)).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"ours");
    for onto in [Onto::Nothing, Onto::If(&|| false)] {
        std::fs::remove_file(&path).unwrap();
        land(&path, b"again", onto).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"again");
    }
    assert_eq!(names_in(&dir), ["a.jpg"]);
    crate::testing::remove_dir_retry(&dir);
}

/// An export that cannot be put in place says so and leaves no
/// temporary file.
#[test]
fn an_export_that_fails_leaves_nothing_behind() {
    let dir = scratch("lands-nowhere");
    std::fs::create_dir(dir.join("a.jpg")).unwrap();
    let e = export_small(&dir.join("a.jpg")).unwrap_err();
    assert!(format!("{e:#}").starts_with("writing "), "{e:#}");
    assert_eq!(names_in(&dir), ["a.jpg"]);
    assert!(export_small(&dir.join("gone").join("a.jpg")).is_err());
    assert_eq!(names_in(&dir), ["a.jpg"]);
    crate::testing::remove_dir_retry(&dir);
}

/// An export over a file keeps its permissions.
#[cfg(unix)]
#[test]
fn an_export_keeps_the_files_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("lands-permitted");
    let path = dir.join("a.jpg");
    std::fs::write(&path, b"before").unwrap();
    let mode = std::fs::Permissions::from_mode(0o640);
    std::fs::set_permissions(&path, mode).unwrap();
    export_small(&path).unwrap();
    let kept = std::fs::metadata(&path).unwrap();
    assert_eq!(kept.permissions().mode() & 0o777, 0o640);
    crate::testing::remove_dir_retry(&dir);
}

/// Nothing is written through a link, to a file or to nothing: where
/// the export may replace what is there the link itself goes, and
/// where it may not the link stays.
#[cfg(unix)]
#[test]
fn an_export_never_writes_through_a_link() {
    let dir = scratch("lands-linked");
    let away = dir.join("away");
    std::fs::create_dir(&away).unwrap();
    std::fs::write(away.join("there"), b"theirs").unwrap();
    let path = dir.join("a.jpg");
    for name in ["there", "nothing"] {
        std::os::unix::fs::symlink(away.join(name), &path).unwrap();
        for onto in [Onto::Nothing, Onto::If(&|| true)] {
            let e = land(&path, b"ours", onto).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{name}");
            assert!(path.is_symlink(), "{name}");
        }
        export_small(&path).unwrap();
        assert!(!path.is_symlink(), "{name}");
        image::open(&path).unwrap();
        assert_eq!(names_in(&dir), ["a.jpg", "away"]);
        assert_eq!(names_in(&away), ["there"]);
        assert_eq!(std::fs::read(away.join("there")).unwrap(), b"theirs");
        std::fs::remove_file(&path).unwrap();
    }
    crate::testing::remove_dir_retry(&dir);
}

/// A name under `/dev` is the user's own word, and what it leads to
/// is what is written: `/dev/stdout` is a link on Linux.
#[cfg(target_os = "linux")]
#[test]
fn an_export_to_a_device_goes_where_it_leads() {
    use std::os::fd::AsRawFd;
    let dir = scratch("lands-device");
    let file = std::fs::File::create(dir.join("out")).unwrap();
    let path = std::path::PathBuf::from(format!("/dev/fd/{}", file.as_raw_fd()));
    land(&path, b"ours", Onto::Any).unwrap();
    assert_eq!(std::fs::read(dir.join("out")).unwrap(), b"ours");
    crate::testing::remove_dir_retry(&dir);
}

/// A read-only file is refused and stays as it was, though a rename
/// could replace it. Root may write one, so there it is not asked.
#[test]
fn an_export_over_a_read_only_file_is_refused() {
    let dir = scratch("lands-read-only");
    let path = dir.join("a.jpg");
    std::fs::write(&path, b"kept").unwrap();
    let writable = std::fs::metadata(&path).unwrap().permissions();
    let mut locked = writable.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&path, locked).unwrap();
    if std::fs::OpenOptions::new().write(true).open(&path).is_err() {
        assert!(export_small(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"kept");
        assert_eq!(names_in(&dir), ["a.jpg"]);
    }
    std::fs::set_permissions(&path, writable).unwrap();
    crate::testing::remove_dir_retry(&dir);
}

fn touch(path: &Path) {
    std::fs::write(path, b"x").unwrap();
}

#[test]
fn the_policy_reads_back_by_name() {
    for p in OnExists::ALL {
        assert_eq!(OnExists::from_name(p.name()), Some(p));
    }
    // The command line says them in lower case.
    assert_eq!(OnExists::from_name("increment"), Some(OnExists::Increment));
    assert_eq!(OnExists::from_name("SKIP"), Some(OnExists::Skip));
    assert_eq!(
        OnExists::from_name(" overwrite "),
        Some(OnExists::Overwrite)
    );
    assert_eq!(OnExists::from_name("rename"), None);
    assert_eq!(OnExists::default(), OnExists::Increment);
}

#[test]
fn a_free_name_is_the_first_one_free() {
    let dir = scratch("increment");
    let asked = dir.join("frame.jpg");
    // Nothing there: the name as asked, whatever the policy.
    for p in OnExists::ALL {
        assert_eq!(p.resolve(&asked), Resolved::Free(asked.clone()));
    }
    touch(&asked);
    assert_eq!(
        OnExists::Increment.resolve(&asked),
        Resolved::Renamed {
            path: dir.join("frame-1.jpg"),
            asked: asked.clone(),
        }
    );
    // With a -1 there already, the next free one.
    touch(&dir.join("frame-1.jpg"));
    touch(&dir.join("frame-2.jpg"));
    assert_eq!(
        OnExists::Increment.resolve(&asked).path(),
        Some(dir.join("frame-3.jpg").as_path())
    );
    // A name that ends in a dash and a number is never a counter:
    // a camera's `DSC-0042` clashes into `DSC-0042-1`, not the next
    // frame's `DSC-0043`, and `frame-1` into `frame-1-1`.
    let cam = dir.join("DSC-0042.jpg");
    touch(&cam);
    assert_eq!(
        OnExists::Increment.resolve(&cam).path(),
        Some(dir.join("DSC-0042-1.jpg").as_path())
    );
    assert_eq!(
        OnExists::Increment.resolve(&dir.join("frame-1.jpg")).path(),
        Some(dir.join("frame-1-1.jpg").as_path())
    );
    // An old ` (2)` is an ordinary name too.
    touch(&dir.join("old (2).jpg"));
    assert_eq!(
        OnExists::Increment.resolve(&dir.join("old (2).jpg")).path(),
        Some(dir.join("old (2)-1.jpg").as_path())
    );
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_numbered_name_still_fits_the_file_system() {
    let dir = scratch("increment-long");
    // A stem at the limit, with a multibyte character at the cut.
    let stem = format!("{}\u{e9}", "a".repeat(250));
    let asked = dir.join(format!("{stem}.jpg"));
    let free = greycard_core::output::numbered(&asked, 1);
    let name = free.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.len() <= 255, "{}", name.len());
    assert!(name.ends_with("-1.jpg"), "{name}");
    // It writes, and a second clash goes on to `-2` at the same length.
    touch(&free);
    assert!(free.exists());
    let again = OnExists::Increment.resolve(&free);
    assert!(again.path().is_some());
    let long = dir.join(format!("{}.jpg", "b".repeat(251)));
    touch(&long);
    let first = OnExists::Increment
        .resolve(&long)
        .path()
        .unwrap()
        .to_path_buf();
    assert!(first.file_name().unwrap().len() <= 255);
    touch(&first);
    let second = OnExists::Increment
        .resolve(&long)
        .path()
        .unwrap()
        .to_path_buf();
    assert!(second.file_name().unwrap().len() <= 255);
    assert_ne!(first, second);
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_dotted_stem_and_a_name_with_no_extension_keep_their_shape() {
    let dir = scratch("increment-stems");
    // The fallback export's own name has two dots in it.
    let dotted = dir.join("IMG_1234.greycard.jpg");
    touch(&dotted);
    assert_eq!(
        OnExists::Increment.resolve(&dotted).path(),
        Some(dir.join("IMG_1234.greycard-1.jpg").as_path())
    );
    let bare = dir.join("export");
    touch(&bare);
    assert_eq!(
        OnExists::Increment.resolve(&bare).path(),
        Some(dir.join("export-1").as_path())
    );
    // A dotfile's name is its stem, not its extension.
    let dotfile = dir.join(".keep");
    touch(&dotfile);
    assert_eq!(
        OnExists::Increment.resolve(&dotfile).path(),
        Some(dir.join(".keep-1").as_path())
    );
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn skip_writes_nothing_and_says_so() {
    let dir = scratch("skip");
    let asked = dir.join("frame.tif");
    touch(&asked);
    let resolved = OnExists::Skip.resolve(&asked);
    assert_eq!(resolved, Resolved::Skipped(asked.clone()));
    assert_eq!(resolved.path(), None);
    assert_eq!(resolved.asked(), asked.as_path());
    let note = resolved.note().expect("a skip says so");
    assert!(
        note.contains("skipped") && note.contains("frame.tif"),
        "{note}"
    );
    // Overwrite writes to the path asked for, and says that too.
    let over = OnExists::Overwrite.resolve(&asked);
    assert_eq!(over.path(), Some(asked.as_path()));
    assert!(over.note().is_some());
    // Nothing in the way is nothing to report.
    assert!(
        OnExists::Skip
            .resolve(&dir.join("new.tif"))
            .note()
            .is_none()
    );
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn overwrite_if_changed_skips_unchanged_and_replaces_changed_or_missing() {
    let dir = scratch("overwrite-if-changed");
    let asked = dir.join("frame.jpg");
    assert_eq!(
        OnExists::from_name("overwrite if changed"),
        Some(OnExists::OverwriteIfChanged)
    );
    assert_eq!(
        OnExists::from_name("overwrite-if-changed"),
        Some(OnExists::OverwriteIfChanged)
    );
    assert_eq!(
        OnExists::ALL,
        [
            OnExists::Increment,
            OnExists::Overwrite,
            OnExists::OverwriteIfChanged,
            OnExists::Skip,
        ]
    );
    assert_eq!(
        OnExists::OverwriteIfChanged.resolve_for(&asked, true),
        Resolved::Free(asked.clone())
    );
    assert_eq!(
        OnExists::OverwriteIfChanged.resolve_for(&asked, false),
        Resolved::Free(asked.clone())
    );
    touch(&asked);
    assert_eq!(
        OnExists::OverwriteIfChanged.resolve_for(&asked, true),
        Resolved::Skipped(asked.clone())
    );
    assert_eq!(
        OnExists::OverwriteIfChanged.resolve_for(&asked, false),
        Resolved::Replaced(asked.clone())
    );
    crate::testing::remove_dir_retry(&dir);
}
