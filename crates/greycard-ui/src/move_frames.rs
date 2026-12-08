//! Moving frames between folders (and across drives/roots): each frame
//! with its `.gcd` sidecars (preserving beside vs `.greycard/` placement),
//! saved asides, XMPs, and camera companion JPEGs.
//!
//! Never a silent overwrite: a name already at the destination, an existing
//! sidecar under either placement, or a short XMP whose stem another picture
//! at the destination answers to leaves the frame whole where it was, named
//! in `skipped`.
//!
//! On the same filesystem a file moves by `std::fs::rename`. Across drives
//! or mount points (`EXDEV`), it streams through [`crate::import::land_with`]
//! (BLAKE3 hashed on write, read back and verified, mtime preserved, renamed
//! into place) and removes the source only after the copy is verified.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::import::Landing;
use crate::{delete, rejects, tr};

/// Ending for temporary files during a cross-device move.
pub const TEMPORARY: &str = ".greycard-move";

/// What a move to a folder did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MoveResult {
    /// The frames moved: `(from, to)`.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// How many moved frames had a `.gcd` sidecar that went with them.
    pub sidecars: usize,
    /// Camera companion JPEGs moved with their raws: `(from, to)`.
    pub companions: Vec<(PathBuf, PathBuf)>,
    /// Camera companion JPEGs that failed to move after their raw did.
    pub companions_left: Vec<(PathBuf, String)>,
    /// Frames left where they were, and why.
    pub skipped: Vec<(PathBuf, String)>,
}

/// Move `chosen` frames (with `listed` as the window's file list, used to
/// tell whether a camera JPEG beside a raw is listed apart as its own frame)
/// into `dest`, carrying every sidecar, XMP, and camera companion JPEG.
///
/// Pure over the disk and paths handed in, so it runs off the window's
/// thread and is tested on scratch folders.
pub fn move_to_folder(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
) -> MoveResult {
    let mut out = MoveResult::default();
    let Ok(dest_meta) = std::fs::metadata(dest) else {
        let why = tr!("{} does not exist", dest.display());
        out.skipped
            .extend(chosen.iter().cloned().map(|f| (f, why.clone())));
        return out;
    };
    if !dest_meta.is_dir() {
        let why = tr!("{} is not a folder", dest.display());
        out.skipped
            .extend(chosen.iter().cloned().map(|f| (f, why.clone())));
        return out;
    }
    let dest_canon = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    let hidden = std::ffi::OsStr::new(greycard_edit::SIDECAR_FOLDER);

    let mut arrived: Vec<PathBuf> = Vec::new();
    let mut pairs = delete::companions_of(chosen, listed, apart);
    let mut folders = delete::Folders::default();
    let mut touched_hidden: HashSet<PathBuf> = HashSet::new();

    for raw in chosen {
        let Some(name) = raw.file_name() else {
            out.skipped.push((raw.clone(), tr!("no file name")));
            continue;
        };
        let parent = raw
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent_canon = dunce::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        if parent_canon == dest_canon {
            out.skipped
                .push((raw.clone(), tr!("it is in this folder already")));
            continue;
        }
        match std::fs::symlink_metadata(raw) {
            Ok(m) if m.file_type().is_symlink() => {
                out.skipped.push((raw.clone(), tr!("it is a link")));
                continue;
            }
            Ok(m) if !m.is_file() => {
                out.skipped.push((raw.clone(), tr!("it is not a file")));
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                out.skipped.push((raw.clone(), e.to_string()));
                continue;
            }
        }

        let dest_raw = dest.join(name);
        let companions = pairs.remove(raw).unwrap_or_default();

        // Gather every sidecar belonging to this frame and its companions:
        // `.gcd` under either placement, their asides, XMPs, and the shared
        // short XMP when a raw and its camera JPEG travel together.
        let primary_gcd = greycard_edit::Sidecar::find(raw);
        let mut all_sidecars = delete::sidecars_of(raw, &mut folders);
        for c in &companions {
            all_sidecars.extend(delete::sidecars_of(c, &mut folders));
        }
        if !companions.is_empty()
            && let Some(shared) = delete::shared_xmp(raw, &companions, &mut folders)
            && !all_sidecars.contains(&shared)
        {
            all_sidecars.push(shared);
        }
        // Deduplicate while preserving order.
        let mut seen = HashSet::new();
        all_sidecars.retain(|p| seen.insert(p.clone()));

        let beside: Vec<(PathBuf, PathBuf)> = all_sidecars
            .into_iter()
            .filter_map(|from| {
                let file = from.file_name()?;
                let to = if from.parent().and_then(Path::file_name) == Some(hidden) {
                    dest.join(hidden).join(file)
                } else {
                    dest.join(file)
                };
                Some((from, to))
            })
            .collect();

        // Check destination collisions before touching anything on disk.
        let gcd = greycard_edit::Sidecar::path_for(&dest_raw);
        let gcds = [
            gcd.clone(),
            dest.join(hidden).join(gcd.file_name().unwrap_or_default()),
        ];
        let there = |to: &Path| {
            tr!(
                "{} is in {} already",
                to.file_name().unwrap_or_default().to_string_lossy(),
                dest.display()
            )
        };
        let companion_there = companions
            .iter()
            .filter_map(|c| c.file_name())
            .find(|n| dest.join(n).exists());

        let taken = if dest_raw.exists() {
            Some(tr!(
                "{} is in {} already",
                name.to_string_lossy(),
                dest.display()
            ))
        } else if let Some(n) = companion_there {
            Some(tr!(
                "{} is in {} already",
                n.to_string_lossy(),
                dest.display()
            ))
        } else if let Some(existing_gcd) = gcds.iter().find(|g| g.exists()) {
            Some(there(existing_gcd))
        } else {
            beside.iter().find_map(|(from, to)| {
                if rejects::is_short_xmp(from, raw)
                    && let Some(owner) = rejects::stem_owner(to, dest, &arrived, &dest_raw)
                {
                    return Some(if to.exists() {
                        there(to)
                    } else {
                        tr!(
                            "{owner} there answers to {} too",
                            to.file_name().unwrap_or_default().to_string_lossy(),
                            owner = owner
                        )
                    });
                }
                to.exists().then(|| there(to))
            })
        };

        if let Some(why) = taken {
            out.skipped.push((raw.clone(), why));
            continue;
        }

        if let Err(e) = relocate(raw, &dest_raw) {
            out.skipped.push((raw.clone(), e.to_string()));
            continue;
        }
        out.moved.push((raw.clone(), dest_raw.clone()));
        arrived.push(dest_raw.clone());

        for c in &companions {
            let Some(n) = c.file_name() else {
                continue;
            };
            let to = dest.join(n);
            match relocate(c, &to) {
                Ok(()) => {
                    arrived.push(to.clone());
                    out.companions.push((c.clone(), to));
                }
                Err(e) => {
                    tracing::warn!("{}: not moved with its raw: {e}", c.display());
                    out.companions_left.push((c.clone(), e.to_string()));
                }
            }
        }

        let mut raw_sidecar_counted = false;
        for (from, to) in &beside {
            if to.parent().is_some_and(|p| !p.exists())
                && let Err(e) = greycard_edit::Sidecar::folder_under(dest)
            {
                tracing::warn!("{}: not moved: {e}", from.display());
                continue;
            }
            if let Some(p) = from.parent()
                && p.file_name() == Some(hidden)
            {
                touched_hidden.insert(p.to_path_buf());
            }
            match relocate(from, to) {
                Ok(()) => {
                    if !raw_sidecar_counted
                        && (Some(from) == primary_gcd.as_ref()
                            || from
                                .extension()
                                .is_some_and(|x| x.eq_ignore_ascii_case("gcd")))
                    {
                        out.sidecars += 1;
                        raw_sidecar_counted = true;
                    }
                }
                Err(e) => tracing::warn!("{}: not moved: {e}", from.display()),
            }
        }
    }

    for dir in touched_hidden {
        delete::remove_if_empty(&dir);
    }

    out
}

/// Move a single file from `from` to `to`: fast atomic `rename` on the same
/// filesystem, falling back to a BLAKE3-verified copy + remove across
/// filesystems (`EXDEV`).
fn relocate(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            relocate_via_copy(from, to).map_err(|err| std::io::Error::other(err.to_string()))
        }
        Err(e) => Err(e),
    }
}

/// True when a `rename` error means source and destination are on different
/// filesystems or volumes.
fn is_cross_device(e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    if e.raw_os_error() == Some(18) {
        return true;
    }
    #[cfg(windows)]
    if e.raw_os_error() == Some(17) {
        return true;
    }
    false
}

/// Copy `from` to `to` through [`crate::import::land_with`] (BLAKE3 verified,
/// mtime preserved, never overwriting), and remove `from` only once `to` has
/// landed. If removing `from` fails, removes `to` so no duplicate is left.
pub(crate) fn relocate_via_copy(from: &Path, to: &Path) -> anyhow::Result<()> {
    let meta = std::fs::metadata(from)?;
    let modified = meta.modified().ok();
    let len = meta.len();
    let mut src = std::fs::File::open(from)?;
    let how = Landing {
        ending: TEMPORARY,
        replace: false,
        ..Landing::default()
    };
    crate::import::land_with(&mut src, modified, Some(len), to, None, &how)?;
    drop(src);
    if let Err(e) = std::fs::remove_file(from) {
        let _ = std::fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::{Placement, Sidecar};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-move-test-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn moves_frame_with_beside_sidecar_xmp_and_companion_jpeg() {
        let root = scratch("beside");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0001.CR3");
        let jpg = src.join("IMG_0001.JPG");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        let xmp = src.join("IMG_0001.xmp");
        std::fs::write(&raw, b"raw-bytes").unwrap();
        std::fs::write(&jpg, b"jpg-bytes").unwrap();
        std::fs::write(&gcd, b"gcd-bytes").unwrap();
        std::fs::write(&xmp, b"xmp-bytes").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert_eq!(res.moved, vec![(raw.clone(), dst.join("IMG_0001.CR3"))]);
        assert_eq!(res.sidecars, 1);
        assert_eq!(
            res.companions,
            vec![(jpg.clone(), dst.join("IMG_0001.JPG"))]
        );
        assert!(res.skipped.is_empty());

        assert!(!raw.exists());
        assert!(!jpg.exists());
        assert!(!gcd.exists());
        assert!(!xmp.exists());
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.CR3")).unwrap(),
            b"raw-bytes"
        );
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.JPG")).unwrap(),
            b"jpg-bytes"
        );
        assert_eq!(
            std::fs::read(Sidecar::path_in(
                &dst.join("IMG_0001.CR3"),
                Placement::Beside
            ))
            .unwrap(),
            b"gcd-bytes"
        );
        assert_eq!(
            std::fs::read(dst.join("IMG_0001.xmp")).unwrap(),
            b"xmp-bytes"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preserves_hidden_sidecar_folder_placement_and_cleans_empty_source_folder() {
        let root = scratch("hidden");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0002.ARW");
        std::fs::write(&raw, b"arw").unwrap();
        Sidecar::folder_under(&src).unwrap();
        let gcd = Sidecar::path_in(&raw, Placement::Folder);
        std::fs::write(&gcd, b"hidden-gcd").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert_eq!(res.moved.len(), 1);
        assert_eq!(res.sidecars, 1);
        assert!(res.skipped.is_empty());

        let dst_gcd = Sidecar::path_in(&dst.join("IMG_0002.ARW"), Placement::Folder);
        assert_eq!(std::fs::read(&dst_gcd).unwrap(), b"hidden-gcd");
        assert!(!src.join(greycard_edit::SIDECAR_FOLDER).exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_same_folder_and_name_collisions_leaving_frame_whole() {
        let root = scratch("collisions");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        std::fs::write(&a, b"src-a").unwrap();
        std::fs::write(&a_gcd, b"src-a-gcd").unwrap();
        // Put a colliding file in dst
        std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        // Both source raw and sidecar stayed untouched
        assert!(a.exists());
        assert!(a_gcd.exists());
        assert_eq!(std::fs::read(dst.join("A.CR3")).unwrap(), b"dst-a");

        // Moving into its own folder is also skipped
        let same = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &src,
            false,
        );
        assert!(same.moved.is_empty());
        assert_eq!(same.skipped.len(), 1);
        assert!(a.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_when_short_xmp_collides_with_other_picture_stem_at_destination() {
        let root = scratch("xmp-stem");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0010.CR3");
        let xmp = src.join("IMG_0010.xmp");
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&xmp, b"xmp").unwrap();
        // Destination has a JPEG of the same stem
        std::fs::write(dst.join("IMG_0010.JPG"), b"other-jpg").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(raw.exists());
        assert!(xmp.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relocate_via_copy_verifies_hash_and_removes_source() {
        let root = scratch("copy-fallback");
        let from = root.join("from.dng");
        let to = root.join("sub").join("to.dng");
        let payload = vec![0x5Au8; 128 * 1024];
        std::fs::write(&from, &payload).unwrap();

        relocate_via_copy(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), payload);

        let _ = std::fs::remove_dir_all(&root);
    }
}
