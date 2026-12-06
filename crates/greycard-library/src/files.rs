//! What the editor opens: which files a path names, a folder's frames
//! or the one file asked for, with the camera's JPEGs beside each raw.
//! It touches the disk (a listing and a canonical path are questions
//! about the disk) but knows nothing of a window.

use std::path::{Path, PathBuf};

use anyhow::Result;

/// Map a .gcd sidecar path to its raw: IMG.CR3.gcd -> IMG.CR3, and
/// .greycard/IMG.CR3.gcd -> IMG.CR3 beside the folder, since a
/// sidecar under the hidden folder belongs to the frame above it.
/// Other paths pass through unchanged.
pub fn sidecar_to_raw(p: PathBuf) -> PathBuf {
    if !p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gcd"))
    {
        return p;
    }
    let raw = p.with_extension("");
    let folder = raw.parent().and_then(Path::file_name)
        == Some(std::ffi::OsStr::new(greycard_edit::SIDECAR_FOLDER));
    match (folder, raw.parent().and_then(Path::parent), raw.file_name()) {
        (true, Some(shoot), Some(name)) => shoot.join(name),
        _ => raw,
    }
}

/// Several paths opened at once, as the Finder sends a selection:
/// each listed as `list_files` lists it, in the order given, a file
/// named twice (or a sidecar beside its raw, or the camera's JPEG
/// beside it) kept once, and the paths that list nothing returned
/// with why.
pub fn list_paths(paths: &[PathBuf], apart: bool) -> (Vec<PathBuf>, Vec<anyhow::Error>) {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut refused = Vec::new();
    for path in paths {
        match list_files(path, apart) {
            Ok(listed) => {
                for f in listed {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
            }
            Err(e) => refused.push(e),
        }
    }
    (files, refused)
}

/// The frames `path` names, as [`list`] finds them.
pub fn list_files(path: &Path, apart: bool) -> Result<Vec<PathBuf>> {
    Ok(list(path, apart)?.frames)
}

/// A folder's frames as [`list_files`] lists them, by their names
/// alone: a HEIF in PQ or HLG is among them, since no head is read.
/// For a count that may be one off, never for what opens.
pub fn frames_by_name(dir: &Path, apart: bool) -> Result<Vec<PathBuf>> {
    Ok(folder(dir, apart, false)?.frames)
}

/// The frames of the folder `dir`, each raw with the camera's JPEGs
/// beside it; a HEIF in PQ or HLG left out where `heads` says to read
/// the heads.
fn folder(dir: &Path, apart: bool, heads: bool) -> Result<crate::pairs::Paired> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| crate::is_indexed_path(p) && p.is_file())
        .filter(|p| !heads || !greycard_core::picture::is_hdr_heif_file(p))
        .collect();
    files.sort();
    Ok(crate::pairs::pair(files, apart))
}

/// What `path` names, as the editor opens it: a folder's frames, or
/// the one file asked for, each raw with the camera's JPEGs beside it
/// (`pairs`). Unless `apart`, a JPEG beside its raw
/// is no frame: a folder's is left out, and one named on its own opens
/// as its raw, as a sidecar named on its own does.
pub fn list(path: &Path, apart: bool) -> Result<crate::pairs::Paired> {
    use crate::pairs;
    // Before the extension: a name with the right ending but no file
    // behind it used to pass and open a blank window that never said
    // anything.
    anyhow::ensure!(path.exists(), "there is no {}", path.display());
    let opens = greycard_core::decode::is_frame_path;
    if path.is_dir() {
        // In a directory, the files the index holds: raws and pictures,
        // not hidden ones (macOS's `._` resource forks on a share).
        // .gcd sidecars are naturally excluded since .gcd is not a raw or
        // picture extension; they stay beside the raws they edit.
        // Only regular files, or links to them: a folder, a named
        // pipe or a socket with a raw's name would hold a thumbnail
        // thread, and the indexer, on a read that never returns.
        // Nor a HEIF in PQ or HLG, which no decode here takes: its head
        // read here, once a listing, as the index's pass reads it.
        folder(path, apart, true)
    } else {
        // For a single file, map .gcd sidecars to their raw files, but
        // ensure the raw actually exists.
        let mapped = sidecar_to_raw(path.to_path_buf());
        // A HEIF in PQ or HLG named on its own is refused, as a
        // folder's listing leaves it out: the one file's head read.
        anyhow::ensure!(
            opens(&mapped) && !greycard_core::picture::is_hdr_heif_file(&mapped),
            "{} is not a RAW, JPEG, PNG or TIFF file (or a .gcd sidecar for one)",
            path.display()
        );
        // If it was a .gcd, verify the raw exists.
        if path != mapped && !mapped.exists() {
            anyhow::bail!(
                "{} names {}, which is not there",
                path.display(),
                mapped.display()
            );
        }
        if apart {
            return Ok(pairs::Paired {
                frames: vec![mapped],
                companions: Vec::new(),
            });
        }
        let raw = match pairs::raw_on_disk(&mapped) {
            Some(raw) => {
                log::info!(
                    "{} is the camera's JPEG of {}; the raw opens",
                    mapped.display(),
                    raw.display()
                );
                raw
            }
            None => mapped,
        };
        Ok(pairs::Paired {
            companions: pairs::companions_of(std::slice::from_ref(&raw)),
            frames: vec![raw],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of this test's own under the temp directory, made.
    fn scratch_dir(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-{what}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dunce::canonicalize(&dir).unwrap()
    }

    #[test]
    fn a_folder_lists_only_its_regular_files() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-regular-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("folder.CR3")).unwrap();
        std::fs::write(dir.join("a.CR3"), b"").unwrap();
        #[cfg(unix)]
        {
            let made = std::process::Command::new("mkfifo")
                .arg(dir.join("pipe.CR3"))
                .status();
            // Without mkfifo on the machine the folder case stands alone.
            if made.is_ok_and(|s| s.success()) {
                assert!(dir.join("pipe.CR3").exists());
            }
        }
        assert_eq!(list_files(&dir, false).unwrap(), vec![dir.join("a.CR3")]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A HEIF in PQ or HLG is no frame of its folder, as since HEIFs
    /// were read: the folder's listing and the index's pass leave it
    /// out, and list the one beside it in sRGB. Its name says picture;
    /// its head, read by those passes alone, says no decode takes it.
    #[test]
    fn a_folder_leaves_out_a_heif_in_pq_or_hlg() {
        use greycard_core::testing::heif::{HLG, PQ, head};
        let dir = scratch_dir("heif-hdr");
        greycard_core::picture::read_heif_under(&dir);
        std::fs::write(dir.join("a.HIF"), head(Some((1, 13, 5)))).unwrap();
        std::fs::write(dir.join("b.HIF"), head(Some((9, PQ, 9)))).unwrap();
        std::fs::write(dir.join("c.heic"), head(Some((9, HLG, 9)))).unwrap();
        let listed = list_files(&dir, false).unwrap();
        assert!(
            list_files(&dir.join("b.HIF"), false).is_err(),
            "named alone"
        );
        let mut lib = crate::Library::open_in_memory().unwrap();
        let report = lib.index_folder(&dir, &mut |_| {}).unwrap();
        let held = lib.count_in_canonical(&dir).unwrap();
        // Once indexed, a second pass reads no head of a row it holds.
        let before = greycard_core::picture::heif_heads_read_under(&dir);
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let again = greycard_core::picture::heif_heads_read_under(&dir) - before;
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!(listed, vec![dir.join("a.HIF")]);
        assert_eq!((report.added, held), (1, 1));
        assert_eq!(again, 2, "only the two it left out, asked again");
    }

    /// A HEIF in PQ that takes an indexed name is asked of its head all
    /// the same: one written over an sRGB one in place, and one come
    /// under the name of a row marked missing. Neither is shown.
    #[test]
    fn a_heif_in_pq_under_a_known_name_is_left_out() {
        use greycard_core::testing::heif::{PQ, head};
        let dir = scratch_dir("heif-hdr-known");
        greycard_core::picture::read_heif_under(&dir);
        let (a, b) = (dir.join("a.HIF"), dir.join("b.HIF"));
        for p in [&a, &b] {
            std::fs::write(p, head(Some((1, 13, 5)))).unwrap();
        }
        let mut lib = crate::Library::open_in_memory().unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let first = lib.count_in_canonical(&dir).unwrap();
        // `b` gone, and its row marked missing.
        std::fs::remove_file(&b).unwrap();
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let after_gone = lib.count_in_canonical(&dir).unwrap();
        // `a` written over in place, at a time of its own; `b` back in PQ.
        let pq = head(Some((9, PQ, 9)));
        for p in [&a, &b] {
            let f = std::fs::File::create(p).unwrap();
            std::io::Write::write_all(&mut &f, &pq).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1))
                .unwrap();
        }
        lib.index_folder(&dir, &mut |_| {}).unwrap();
        let after = lib.count_in_canonical(&dir).unwrap();
        let listed = list_files(&dir, false).unwrap();
        drop(lib);
        greycard_core::testing::remove_dir_retry(&dir);
        assert_eq!((first, after_gone), (2, 1));
        assert_eq!(after, 0, "neither in PQ is a frame");
        assert!(listed.is_empty(), "{listed:?}");
    }

    #[test]
    fn a_file_that_is_not_there_is_refused_by_name() {
        // The extension is one the editor opens, so the old check
        // passed it through and the window came up empty.
        // A name of this run's own: the temp directory is shared, and
        // another worktree may be running these tests too.
        let name = format!(
            "greycard-no-such-frame-{}-{}.CR3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let missing = std::env::temp_dir().join(&name);
        let e = list_files(&missing, false).expect_err("a missing file is an error");
        let said = e.to_string();
        assert!(said.contains(&name), "{said}");

        // A file that is there is listed as before.
        std::fs::write(&missing, b"not a raw, but a file").unwrap();
        assert_eq!(list_files(&missing, false).unwrap(), vec![missing.clone()]);
        std::fs::remove_file(&missing).unwrap();
    }

    #[test]
    fn list_paths_keeps_each_file_once_and_says_what_it_refused() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-list-paths-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.CR3"), dir.join("b.RAF"));
        for p in [&a, &b] {
            std::fs::write(p, b"").unwrap();
        }
        let gcd = dir.join("a.CR3.gcd");
        std::fs::write(&gcd, b"{}").unwrap();
        let missing = dir.join("gone.NEF");
        // The Finder's order, not the name's; the sidecar is its raw,
        // already listed.
        let (files, refused) = list_paths(&[b.clone(), a.clone(), gcd, missing], false);
        assert_eq!(files, vec![b, a]);
        assert_eq!(refused.len(), 1);
        assert!(refused[0].to_string().contains("gone.NEF"));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_sidecar_under_the_folder_names_the_frame_above_it() {
        let under = PathBuf::from("/shoot/.greycard/IMG_0001.CR3.gcd");
        assert_eq!(sidecar_to_raw(under), PathBuf::from("/shoot/IMG_0001.CR3"));
        // Only that folder: a `.gcd` in any other folder is beside
        // its raw.
        let elsewhere = PathBuf::from("/shoot/edits/IMG_0001.CR3.gcd");
        assert_eq!(
            sidecar_to_raw(elsewhere),
            PathBuf::from("/shoot/edits/IMG_0001.CR3")
        );
    }

    /// A JPEG beside a raw of its name, in any case, is the raw's and
    /// no frame; a JPEG alone is one, and so is each of two raws of one
    /// stem, the camera's taking the JPEG. Apart, every file is a frame.
    /// A JPEG named on its own opens as its raw, as a sidecar does.
    #[test]
    fn a_folders_jpegs_beside_their_raws_are_the_raws() {
        let dir = scratch_dir("list-pairs");
        for name in [
            "IMG_1.CR3",
            "IMG_1.JPG",
            "IMG_2.jpg",
            "img_3.nef",
            "IMG_3.JPEG",
            "DSCF4.DNG",
            "DSCF4.RAF",
            "dscf4.jpg",
            "IMG_5.CR3",
            "IMG_5.png",
        ] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let listed = list(&dir, false).unwrap();
        let names = |files: &[PathBuf]| -> Vec<String> {
            files
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names(&listed.frames),
            [
                "DSCF4.DNG",
                "DSCF4.RAF",
                "IMG_1.CR3",
                "IMG_2.jpg",
                "IMG_5.CR3",
                "IMG_5.png",
                "img_3.nef",
            ]
        );
        assert_eq!(
            listed.companions,
            [
                (dir.join("DSCF4.RAF"), vec![dir.join("dscf4.jpg")]),
                (dir.join("IMG_1.CR3"), vec![dir.join("IMG_1.JPG")]),
                (dir.join("img_3.nef"), vec![dir.join("IMG_3.JPEG")]),
            ]
        );
        let apart = list(&dir, true).unwrap();
        assert_eq!(apart.frames.len(), 10);
        assert!(apart.companions.is_empty());
        // Named on its own: the companion opens its raw, with the pair
        // found; apart, it opens as itself.
        let named = list(&dir.join("IMG_1.JPG"), false).unwrap();
        assert_eq!(named.frames, [dir.join("IMG_1.CR3")]);
        assert_eq!(
            named.companions,
            [(dir.join("IMG_1.CR3"), vec![dir.join("IMG_1.JPG")])]
        );
        assert_eq!(
            list_files(&dir.join("IMG_1.JPG"), true).unwrap(),
            [dir.join("IMG_1.JPG")]
        );
        assert_eq!(
            list_files(&dir.join("IMG_2.jpg"), false).unwrap(),
            [dir.join("IMG_2.jpg")]
        );
        // Two paths of one pair given at once are its one frame.
        let (files, refused) = list_paths(&[dir.join("IMG_1.JPG"), dir.join("IMG_1.CR3")], false);
        assert!(refused.is_empty());
        assert_eq!(files, [dir.join("IMG_1.CR3")]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_folder_listing_skips_the_hidden_folder() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-list-hidden-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let hidden = dir.join(greycard_edit::SIDECAR_FOLDER);
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::write(dir.join("a.CR3"), b"raw").unwrap();
        std::fs::write(hidden.join("a.CR3.gcd"), b"{}").unwrap();
        let files = list_files(&dir, false).unwrap();
        assert_eq!(files, vec![dir.join("a.CR3")]);
        // And the sidecar under it opens as its frame.
        assert_eq!(
            list_files(&hidden.join("a.CR3.gcd"), false).unwrap(),
            vec![dir.join("a.CR3")]
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// macOS's `._` resource forks and `.DS_Store` beside a raw on a
    /// share are no frames, and give the raw no companion.
    #[test]
    fn a_folder_listing_skips_hidden_files() {
        let dir = std::env::temp_dir().join(format!(
            "greycard-list-dotfiles-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "IMG.CR3",
            "._IMG.CR3",
            "._IMG.xmp",
            "._IMG.JPG",
            ".DS_Store",
        ] {
            std::fs::write(dir.join(name), b"mac").unwrap();
        }
        let listed = list(&dir, false).unwrap();
        assert_eq!(listed.frames, vec![dir.join("IMG.CR3")]);
        assert!(listed.companions.is_empty());
        assert_eq!(list_files(&dir, true).unwrap(), vec![dir.join("IMG.CR3")]);
        // Named by hand, a hidden file still opens as what it says.
        let named = dir.join("._IMG.CR3");
        assert_eq!(list_files(&named, false).unwrap(), vec![named]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn sidecar_to_raw_maps_gcd_to_raw_and_leaves_others_alone() {
        use std::path::PathBuf;

        let cr3 = PathBuf::from("IMG_0001.CR3");
        assert_eq!(sidecar_to_raw(cr3.clone()), cr3);

        let gcd = PathBuf::from("IMG_0001.CR3.gcd");
        let raw = PathBuf::from("IMG_0001.CR3");
        assert_eq!(sidecar_to_raw(gcd), raw);

        let jpeg = PathBuf::from("photo.JPG");
        assert_eq!(sidecar_to_raw(jpeg.clone()), jpeg);

        let gcd_jpeg = PathBuf::from("photo.JPG.gcd");
        let jpeg_raw = PathBuf::from("photo.JPG");
        assert_eq!(sidecar_to_raw(gcd_jpeg), jpeg_raw);
    }

    #[test]
    fn sidecar_mapping_preserves_directory_paths() {
        use std::path::PathBuf;

        let dir_raw = PathBuf::from("/path/to/IMG_0001.CR3");
        assert_eq!(sidecar_to_raw(dir_raw.clone()), dir_raw);

        let dir_gcd = PathBuf::from("/path/to/IMG_0001.CR3.gcd");
        let dir_expected = PathBuf::from("/path/to/IMG_0001.CR3");
        assert_eq!(sidecar_to_raw(dir_gcd), dir_expected);
    }
}
