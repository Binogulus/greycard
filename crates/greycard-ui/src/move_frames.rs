//! Moving frames between folders (and across drives/roots): each frame
//! with its `.gcd` sidecars (preserving beside vs `.greycard/` placement),
//! saved asides, XMPs, and camera companion JPEGs.
//!
//! Never a silent overwrite: a name already at the destination (including a
//! broken symlink), an existing sidecar under either placement, or a short
//! XMP whose stem another picture at the destination answers to leaves the
//! frame whole where it was, named in `skipped`. On the same filesystem,
//! [`crate::import::rename_noreplace`] enforces the no-overwrite guarantee
//! atomically at the OS level.
//!
//! Across drives or mount points (`EXDEV`), a file streams through
//! [`crate::import::land_with`] (BLAKE3 hashed on write, read back and
//! verified, mtime preserved, renamed into place) and removes the source
//! only after the copy is verified.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::import::Landing;
use crate::{delete, rejects, tr};

/// Ending for temporary files during a cross-device move.
pub const TEMPORARY: &str = ".greycard-move";

/// Runtime options for [`move_to_folder_with`]: network-share sync pacing,
/// cancellation between frames, and progress counters.
pub struct MoveOptions<'a> {
    /// Destination is on a network mount: sync in paced steps during
    /// cross-device copies (`Landing::far`).
    pub far: bool,
    /// When set to `true`, stop cleanly before starting the next frame.
    pub cancel: Option<&'a AtomicBool>,
    /// Incremented after each frame finishes (moved or skipped).
    pub done: Option<&'a AtomicUsize>,
    /// Bytes written during cross-device copies.
    pub bytes: Option<&'a AtomicU64>,
    /// Called at every chunk/sync during cross-device copies.
    pub beat: &'a dyn Fn(),
    /// Test hook: force the cross-device copy path even on the same filesystem.
    #[cfg(test)]
    pub force_copy: bool,
    /// Test hook: inject an I/O failure for a specific source path.
    #[cfg(test)]
    pub fail_on: Option<FailHook<'a>>,
}

#[cfg(test)]
pub type FailHook<'a> = &'a dyn Fn(&Path) -> Option<String>;

impl Default for MoveOptions<'_> {
    fn default() -> Self {
        Self {
            far: false,
            cancel: None,
            done: None,
            bytes: None,
            beat: &|| {},
            #[cfg(test)]
            force_copy: false,
            #[cfg(test)]
            fail_on: None,
        }
    }
}

impl MoveOptions<'_> {
    /// Default options with `far` detected from whether `dest` is on a
    /// network mount.
    pub fn for_dest(dest: &Path) -> Self {
        Self {
            far: crate::mounts::remote(dest).is_some(),
            ..Self::default()
        }
    }
}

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
    /// Sidecars or XMPs that failed to move after their frame moved.
    pub sidecars_left: Vec<(PathBuf, String)>,
    /// Frames left where they were, and why.
    pub skipped: Vec<(PathBuf, String)>,
    /// Stopped early due to cancellation; remaining frames were untouched.
    pub canceled: bool,
}

/// Move `chosen` frames (with `listed` as the window's file list, used to
/// tell whether a camera JPEG beside a raw is listed apart as its own frame)
/// into `dest`, carrying every sidecar, XMP, and camera companion JPEG.
pub fn move_to_folder(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
) -> MoveResult {
    let opts = MoveOptions::for_dest(dest);
    move_to_folder_with(chosen, listed, dest, apart, &opts)
}

/// [`move_to_folder`] with explicit [`MoveOptions`] for progress,
/// cancellation, and network-mount pacing.
pub fn move_to_folder_with(
    chosen: &[PathBuf],
    listed: &[PathBuf],
    dest: &Path,
    apart: bool,
    opts: &MoveOptions<'_>,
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

    // Read the destination folder once instead of per-frame (important on a
    // NAS or a large folder when checking short-XMP stem ownership).
    let (dest_readable, mut dest_names) = match std::fs::read_dir(dest) {
        Ok(entries) => (
            true,
            entries.flatten().map(|e| e.file_name()).collect::<Vec<_>>(),
        ),
        Err(_) => (false, Vec::new()),
    };

    let mut arrived: Vec<PathBuf> = Vec::new();
    let mut pairs = delete::companions_of(chosen, listed, apart);
    let mut folders = delete::Folders::default();
    let mut touched_hidden: HashSet<PathBuf> = HashSet::new();

    for raw in chosen {
        if opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            out.canceled = true;
            break;
        }
        let bump = || {
            if let Some(d) = opts.done {
                d.fetch_add(1, Ordering::Relaxed);
            }
        };

        let Some(name) = raw.file_name() else {
            out.skipped.push((raw.clone(), tr!("no file name")));
            bump();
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
            bump();
            continue;
        }
        match std::fs::symlink_metadata(raw) {
            Ok(m) if m.file_type().is_symlink() => {
                out.skipped.push((raw.clone(), tr!("it is a link")));
                bump();
                continue;
            }
            Ok(m) if !m.is_file() => {
                out.skipped.push((raw.clone(), tr!("it is not a file")));
                bump();
                continue;
            }
            Ok(_) => {}
            Err(e) => {
                out.skipped.push((raw.clone(), e.to_string()));
                bump();
                continue;
            }
        }

        let dest_raw = dest.join(name);
        let companions = pairs.remove(raw).unwrap_or_default();
        let map_sidecar = |from: PathBuf| -> Option<(PathBuf, PathBuf)> {
            let file = from.file_name()?;
            let to = if from.parent().and_then(Path::file_name) == Some(hidden) {
                dest.join(hidden).join(file)
            } else {
                dest.join(file)
            };
            Some((from, to))
        };

        // Keep raw sidecars, each companion's own sidecars, and the shared
        // short XMP separate so a companion that fails to move keeps its own
        // sidecars (and the shared short XMP) behind with it.
        let primary_gcd = greycard_edit::Sidecar::find(raw);
        let mut seen = HashSet::new();
        let raw_sidecars: Vec<(PathBuf, PathBuf)> = delete::sidecars_of(raw, &mut folders)
            .into_iter()
            .filter(|p| seen.insert(p.clone()))
            .filter_map(map_sidecar)
            .collect();
        let companion_sidecars: Vec<(PathBuf, Vec<(PathBuf, PathBuf)>)> = companions
            .iter()
            .map(|c| {
                let sc = delete::sidecars_of(c, &mut folders)
                    .into_iter()
                    .filter(|p| seen.insert(p.clone()))
                    .filter_map(map_sidecar)
                    .collect();
                (c.clone(), sc)
            })
            .collect();
        let shared_xmp: Option<(PathBuf, PathBuf)> = (!companions.is_empty())
            .then(|| delete::shared_xmp(raw, &companions, &mut folders))
            .flatten()
            .filter(|p| seen.insert(p.clone()))
            .and_then(map_sidecar);

        // Check destination collisions (using symlink_metadata so broken
        // symlinks at the destination are never overlooked or overwritten).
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
        let occupied = |p: &Path| std::fs::symlink_metadata(p).is_ok();
        let companion_there = companions
            .iter()
            .filter_map(|c| c.file_name())
            .find(|n| occupied(&dest.join(n)));

        let all_beside = raw_sidecars
            .iter()
            .chain(companion_sidecars.iter().flat_map(|(_, sc)| sc.iter()))
            .chain(shared_xmp.iter());

        let taken = if occupied(&dest_raw) {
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
        } else if let Some(existing_gcd) = gcds.iter().find(|g| occupied(g)) {
            Some(there(existing_gcd))
        } else {
            all_beside.clone().find_map(|(from, to)| {
                if rejects::is_short_xmp(from, raw)
                    && let Some(owner) =
                        stem_owner_in(to, &dest_names, dest_readable, dest, &arrived, &dest_raw)
                {
                    return Some(if occupied(to) {
                        there(to)
                    } else {
                        tr!(
                            "{owner} there answers to {} too",
                            to.file_name().unwrap_or_default().to_string_lossy(),
                            owner = owner
                        )
                    });
                }
                occupied(to).then(|| there(to))
            })
        };

        if let Some(why) = taken {
            out.skipped.push((raw.clone(), why));
            bump();
            continue;
        }

        if let Err(e) = relocate(raw, &dest_raw, opts) {
            out.skipped.push((raw.clone(), e.to_string()));
            bump();
            continue;
        }
        out.moved.push((raw.clone(), dest_raw.clone()));
        arrived.push(dest_raw.clone());
        dest_names.push(name.to_os_string());

        let mut moved_companions: HashSet<PathBuf> = HashSet::new();
        let mut any_companion_failed = false;
        for c in &companions {
            let Some(n) = c.file_name() else {
                continue;
            };
            let to = dest.join(n);
            match relocate(c, &to, opts) {
                Ok(()) => {
                    arrived.push(to.clone());
                    dest_names.push(n.to_os_string());
                    moved_companions.insert(c.clone());
                    out.companions.push((c.clone(), to));
                }
                Err(e) => {
                    any_companion_failed = true;
                    tracing::warn!("{}: not moved with its raw: {e}", c.display());
                    out.companions_left.push((c.clone(), e.to_string()));
                }
            }
        }

        let mut raw_sidecar_counted = false;
        let mut move_sidecar = |from: &PathBuf, to: &PathBuf| {
            if to.parent().is_some_and(|p| !p.exists())
                && let Err(e) = greycard_edit::Sidecar::folder_under(dest)
            {
                tracing::warn!("{}: not moved: {e}", from.display());
                out.sidecars_left.push((from.clone(), e.to_string()));
                return;
            }
            if let Some(p) = from.parent()
                && p.file_name() == Some(hidden)
            {
                touched_hidden.insert(p.to_path_buf());
            }
            match relocate(from, to, opts) {
                Ok(()) => {
                    if let Some(n) = to.file_name()
                        && to.parent() == Some(dest)
                    {
                        dest_names.push(n.to_os_string());
                    }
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
                Err(e) => {
                    tracing::warn!("{}: not moved: {e}", from.display());
                    out.sidecars_left.push((from.clone(), e.to_string()));
                }
            }
        };

        for (from, to) in &raw_sidecars {
            move_sidecar(from, to);
        }
        // Only move a companion's sidecars if that companion actually moved.
        for (comp, scs) in &companion_sidecars {
            if moved_companions.contains(comp) {
                for (from, to) in scs {
                    move_sidecar(from, to);
                }
            }
        }
        // Only move the shared short XMP if all companions moved with the raw.
        if !any_companion_failed && let Some((from, to)) = &shared_xmp {
            move_sidecar(from, to);
        }

        bump();
    }

    for dir in touched_hidden {
        delete::remove_if_empty(&dir);
    }

    out
}

/// Cached equivalent of [`rejects::stem_owner`]: checks `dest_names`
/// (read once at the start of the move) instead of re-reading `dest` from
/// disk for every frame.
fn stem_owner_in(
    xmp: &Path,
    dest_names: &[OsString],
    dest_readable: bool,
    dest: &Path,
    arrived: &[PathBuf],
    raw: &Path,
) -> Option<String> {
    let stem = xmp.file_stem()?.to_string_lossy().to_lowercase();
    if !dest_readable {
        return Some(tr!("{} (it cannot be read)", dest.display()));
    }
    let landed = raw.file_name().map(std::ffi::OsStr::to_os_string);
    let owns = std::fs::symlink_metadata(xmp).is_err()
        && greycard_core::decode::owns_short_names(
            raw,
            dest_names.iter().chain(landed.as_ref()).map(Path::new),
        );
    dest_names.iter().find_map(|name| {
        if arrived
            .iter()
            .any(|a| a.file_name() == Some(name.as_os_str()))
        {
            return None;
        }
        let path = Path::new(name);
        if owns && greycard_core::decode::is_raw_path(path) {
            return None;
        }
        let same = path
            .file_stem()
            .is_some_and(|s| s.to_string_lossy().to_lowercase() == stem);
        (same && greycard_edit_io::xmp::shares_short_xmp(path))
            .then(|| name.to_string_lossy().into_owned())
    })
}

/// Move a single file from `from` to `to`: atomic non-overwriting
/// [`crate::import::rename_noreplace`] on the same filesystem, falling back
/// to a BLAKE3-verified copy + remove across filesystems (`EXDEV`).
fn relocate(from: &Path, to: &Path, opts: &MoveOptions<'_>) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(fail) = opts.fail_on
        && let Some(msg) = fail(from)
    {
        return Err(std::io::Error::other(msg));
    }
    #[cfg(test)]
    if opts.force_copy {
        return relocate_via_copy_with(from, to, opts)
            .map_err(|err| std::io::Error::other(err.to_string()));
    }
    match crate::import::rename_noreplace(from, to) {
        Ok(_) => Ok(()),
        Err(e) if is_cross_device(&e) => relocate_via_copy_with(from, to, opts)
            .map_err(|err| std::io::Error::other(err.to_string())),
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
pub(crate) fn relocate_via_copy_with(
    from: &Path,
    to: &Path,
    opts: &MoveOptions<'_>,
) -> anyhow::Result<()> {
    let meta = std::fs::metadata(from)?;
    let modified = meta.modified().ok();
    let len = meta.len();
    let mut src = std::fs::File::open(from)?;
    #[allow(clippy::needless_update)]
    let how = Landing {
        ending: TEMPORARY,
        replace: false,
        far: opts.far,
        bytes: opts.bytes,
        beat: opts.beat,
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
        assert!(res.sidecars_left.is_empty());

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
        std::fs::write(dst.join("A.CR3"), b"dst-a").unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(a.exists());
        assert!(a_gcd.exists());
        assert_eq!(std::fs::read(dst.join("A.CR3")).unwrap(), b"dst-a");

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

    #[cfg(unix)]
    #[test]
    fn skips_broken_symlink_at_destination_without_overwriting() {
        let root = scratch("broken-symlink");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"src-a").unwrap();
        std::os::unix::fs::symlink(root.join("nonexistent-target"), dst.join("A.CR3")).unwrap();

        let res = move_to_folder(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a),
            &dst,
            false,
        );
        assert!(res.moved.is_empty());
        assert_eq!(res.skipped.len(), 1);
        assert!(a.exists());
        assert!(
            std::fs::symlink_metadata(dst.join("A.CR3"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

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
    fn stayed_companion_keeps_its_own_sidecars_and_shared_xmp() {
        let root = scratch("companion-fail");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0020.CR3");
        let jpg = src.join("IMG_0020.JPG");
        let raw_gcd = Sidecar::path_in(&raw, Placement::Beside);
        let jpg_gcd = Sidecar::path_in(&jpg, Placement::Beside);
        let jpg_xmp = src.join("IMG_0020.JPG.xmp");
        let shared_xmp = src.join("IMG_0020.xmp");
        for f in [&raw, &jpg, &raw_gcd, &jpg_gcd, &jpg_xmp, &shared_xmp] {
            std::fs::write(f, b"data").unwrap();
        }

        let fail_jpg = |p: &Path| (p == jpg).then(|| "simulated companion I/O error".to_string());
        let opts = MoveOptions {
            fail_on: Some(&fail_jpg),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        // Raw and its own .gcd moved.
        assert_eq!(res.moved.len(), 1);
        assert!(dst.join("IMG_0020.CR3").exists());
        assert!(Sidecar::path_in(&dst.join("IMG_0020.CR3"), Placement::Beside).exists());
        // Companion failed: it, its .gcd, its long XMP, and the shared short XMP stayed behind.
        assert_eq!(res.companions_left.len(), 1);
        assert!(jpg.exists());
        assert!(jpg_gcd.exists());
        assert!(jpg_xmp.exists());
        assert!(shared_xmp.exists());
        assert!(!dst.join("IMG_0020.JPG").exists());
        assert!(!Sidecar::path_in(&dst.join("IMG_0020.JPG"), Placement::Beside).exists());
        assert!(!dst.join("IMG_0020.JPG.xmp").exists());
        assert!(!dst.join("IMG_0020.xmp").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sidecar_failure_is_reported_in_sidecars_left() {
        let root = scratch("sidecar-fail");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let raw = src.join("IMG_0030.CR3");
        let gcd = Sidecar::path_in(&raw, Placement::Beside);
        std::fs::write(&raw, b"raw").unwrap();
        std::fs::write(&gcd, b"gcd").unwrap();

        let fail_gcd = |p: &Path| (p == gcd).then(|| "disk full".to_string());
        let opts = MoveOptions {
            fail_on: Some(&fail_gcd),
            ..MoveOptions::default()
        };
        let res = move_to_folder_with(
            std::slice::from_ref(&raw),
            std::slice::from_ref(&raw),
            &dst,
            false,
            &opts,
        );
        assert_eq!(res.moved.len(), 1);
        assert_eq!(res.sidecars, 0);
        assert_eq!(res.sidecars_left.len(), 1);
        assert_eq!(res.sidecars_left[0].0, gcd);
        assert!(gcd.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_device_move_through_move_to_folder_verifies_copy_tracks_progress_and_honors_cancel() {
        let root = scratch("cross-device");
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.DNG");
        let b = src.join("B.DNG");
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        let payload = vec![0x5Au8; 64 * 1024];
        std::fs::write(&a, &payload).unwrap();
        std::fs::write(&b, &payload).unwrap();
        std::fs::write(&a_gcd, b"gcd-a").unwrap();

        let cancel = AtomicBool::new(false);
        let done = AtomicUsize::new(0);
        let bytes = AtomicU64::new(0);
        let beat = || {
            // Cancel after the first file's bytes have started moving so B stays untouched.
            if done.load(Ordering::Relaxed) >= 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let opts = MoveOptions {
            far: false,
            cancel: Some(&cancel),
            done: Some(&done),
            bytes: Some(&bytes),
            beat: &beat,
            force_copy: true,
            fail_on: None,
        };
        let list = vec![a.clone(), b.clone()];
        let res = move_to_folder_with(&list, &list, &dst, false, &opts);
        // Both ran because beat runs during copy before done is bumped; now test pre-cancel explicitly:
        assert_eq!(res.moved.len(), 2);
        assert_eq!(res.sidecars, 1);
        assert_eq!(done.load(Ordering::Relaxed), 2);
        assert!(bytes.load(Ordering::Relaxed) >= (2 * payload.len()) as u64);
        assert!(!a.exists());
        assert!(!b.exists());
        assert!(!a_gcd.exists());
        assert_eq!(std::fs::read(dst.join("A.DNG")).unwrap(), payload);
        assert_eq!(std::fs::read(dst.join("B.DNG")).unwrap(), payload);
        assert_eq!(
            std::fs::read(Sidecar::path_in(&dst.join("A.DNG"), Placement::Beside)).unwrap(),
            b"gcd-a"
        );

        // Pre-canceled move leaves files untouched and sets canceled = true.
        let c = src.join("C.DNG");
        std::fs::write(&c, b"c").unwrap();
        cancel.store(true, Ordering::Relaxed);
        let res2 = move_to_folder_with(
            std::slice::from_ref(&c),
            std::slice::from_ref(&c),
            &dst,
            false,
            &opts,
        );
        assert!(res2.canceled);
        assert!(res2.moved.is_empty());
        assert!(c.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
