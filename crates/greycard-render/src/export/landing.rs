//! An export's bytes put in their place.

use std::path::Path;

/// What [`land`] may put a file in place of. The name was chosen before
/// the picture was developed, and another program may have been there
/// since.
pub enum Onto<'a> {
    /// Whatever is there.
    Any,
    /// Nothing: a file there stays.
    Nothing,
    /// A file this still says yes of, asked at the last moment; any
    /// other there stays.
    If(&'a dyn Fn() -> bool),
}

/// An export's bytes put at `path` whole: written and synced under a
/// temporary name beside it and renamed over it, as a sidecar is
/// ([`greycard_edit::Staged`]), so a quit, a crash, or a full disk
/// leaves the file that was there, or none, and never a cut-off one.
///
/// What a write into the file itself kept is kept: the file's
/// permissions stay, and a file that may not be written is refused,
/// which a rename alone would replace. What is no plain file (a pipe)
/// has nothing to replace and is written straight.
///
/// Nothing is written through a link: the folder may be somebody else's,
/// and the link one they left there. Onto anything, the link itself is
/// replaced, and otherwise it stays, as a file we did not make. Only
/// under `/dev`, a name the user typed, is what it leads to written
/// (`/dev/stdout` is a link on Linux).
///
/// A file there that `onto` does not take is an error of kind
/// `AlreadyExists`, the file as it was and no temporary one left. Onto
/// nothing, the rename itself refuses to replace
/// ([`greycard_edit::Staged::commit_new`]); a file asked about is asked
/// just before its rename, which is as near as a rename comes.
pub fn land(path: &Path, bytes: &[u8], onto: Onto) -> std::io::Result<()> {
    let taken = || Err(std::io::ErrorKind::AlreadyExists.into());
    let device = path.starts_with("/dev");
    let looked = if device {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    let there = match looked {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let staged = greycard_edit::Staged::write(path, bytes)?;
            return match onto {
                Onto::Any => staged.commit(),
                Onto::Nothing | Onto::If(_) => staged.commit_new(),
            };
        }
        Err(e) => return Err(e),
    };
    if matches!(onto, Onto::Nothing) {
        return taken();
    }
    if there.file_type().is_symlink() {
        // The rename takes the link's place, not its target's.
        return match onto {
            Onto::Any => greycard_edit::Staged::write(path, bytes)?.commit(),
            Onto::Nothing | Onto::If(_) => taken(),
        };
    }
    if !there.is_file() {
        return std::fs::write(path, bytes);
    }
    // Opened for writing and not cut: only whether it may be.
    drop(std::fs::OpenOptions::new().write(true).open(path)?);
    let target = if device && path.is_symlink() {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let staged = greycard_edit::Staged::write(&target, bytes)?;
    // A volume with no permissions to set still takes the export.
    if let Err(e) = std::fs::set_permissions(staged.temp(), there.permissions()) {
        tracing::debug!("{}: its permissions not kept: {e}", target.display());
    }
    if let Onto::If(still) = onto
        && !still()
    {
        return taken();
    }
    staged.commit()
}

#[cfg(test)]
mod tests;
