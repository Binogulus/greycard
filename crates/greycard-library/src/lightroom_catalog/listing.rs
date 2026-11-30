//! The catalog's folders, each listed once, for the import's look at
//! its files: whether each file is there and whether it may have a
//! sidecar, from one listing a folder rather than a look at each file
//! and at each of its sidecar's two places (three round trips a frame
//! over a share, where a folder's listing is one or two for fifty).
//!
//! A listing only ever spares a look whose answer it is sure of: a file
//! listed by its exact name as a file is there; a frame listed so whose
//! folder, and whose folder's sidecar folder, list nothing of its
//! sidecar's name told without case has none. Anything else (a name
//! listed in another case or another Unicode form, a link, a folder that
//! will not list) is looked at as before, so a volume that does not tell
//! case, or normalizes names, answers as it did.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// How a name is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    /// A link or anything else: looked at.
    Other,
}

/// One folder's names.
struct Listing {
    exact: HashMap<OsString, Kind>,
    /// Every name lowercased, for a sidecar told without case.
    lower: HashSet<String>,
}

impl Listing {
    fn of(dir: &Path) -> Option<Listing> {
        let mut exact = HashMap::new();
        let mut lower = HashSet::new();
        for entry in std::fs::read_dir(dir).ok()? {
            let entry = entry.ok()?;
            let kind = match entry.file_type() {
                Ok(t) if t.is_file() => Kind::File,
                Ok(t) if t.is_dir() => Kind::Folder,
                _ => Kind::Other,
            };
            let name = entry.file_name();
            lower.insert(name.to_string_lossy().to_lowercase());
            exact.insert(name, kind);
        }
        Some(Listing { exact, lower })
    }
}

/// The folders listed so far, none for one that would not list.
#[derive(Default)]
pub(super) struct Listings {
    dirs: HashMap<PathBuf, Option<Listing>>,
}

impl Listings {
    fn listing(&mut self, dir: &Path) -> Option<&Listing> {
        self.dirs
            .entry(dir.to_path_buf())
            .or_insert_with(|| Listing::of(dir))
            .as_ref()
    }

    /// How `path` is listed in its folder by its exact name; none when
    /// it is not, or the folder will not list.
    fn kind(&mut self, path: &Path) -> Option<Kind> {
        #[cfg(test)]
        if super::bench::the_old_way(path) {
            return None;
        }
        let (dir, name) = (path.parent()?, path.file_name()?);
        self.listing(dir)?.exact.get(name).copied()
    }

    /// Whether `path` is a file, as [`Path::is_file`] says.
    pub(super) fn is_file(&mut self, path: &Path) -> bool {
        match self.kind(path) {
            Some(Kind::File) => true,
            Some(Kind::Folder) => false,
            Some(Kind::Other) | None => path.is_file(),
        }
    }

    /// Whether the frame at `raw` may have a sidecar: false only when
    /// the listings are sure it has none.
    pub(super) fn may_have_sidecar(&mut self, raw: &Path) -> bool {
        if self.kind(raw) != Some(Kind::File) {
            return true;
        }
        let Some(dir) = raw.parent() else {
            return true;
        };
        let name = greycard_edit::Sidecar::path_in(raw, greycard_edit::Placement::Beside)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let folder = greycard_edit::SIDECAR_FOLDER;
        let Some(listing) = self.listing(dir) else {
            return true;
        };
        if listing.lower.contains(&name) {
            return true;
        }
        if !listing.lower.contains(&folder.to_lowercase()) {
            return false;
        }
        // The sidecar folder by its exact name; in another case, or as
        // a link, it is looked at.
        if listing.exact.get(std::ffi::OsStr::new(folder)) != Some(&Kind::Folder) {
            return true;
        }
        self.listing(&dir.join(folder))
            .is_none_or(|l| l.lower.contains(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::scratch;

    #[test]
    fn a_listing_spares_only_the_looks_it_is_sure_of() {
        let dir = scratch("lrcat-listing");
        let shoot = dir.join("shoot");
        std::fs::create_dir_all(shoot.join(greycard_edit::SIDECAR_FOLDER)).unwrap();
        for n in ["A.CR3", "B.CR3", "C.CR3", "D.CR3", "A.CR3.gcd"] {
            std::fs::write(shoot.join(n), b"x").unwrap();
        }
        std::fs::write(
            shoot.join(greycard_edit::SIDECAR_FOLDER).join("b.cr3.GCD"),
            b"x",
        )
        .unwrap();
        std::fs::create_dir_all(shoot.join("E.CR3")).unwrap();
        let mut l = Listings::default();
        for (name, file) in [
            ("A.CR3", true),
            ("E.CR3", false),
            ("gone.CR3", false),
            ("x/y.CR3", false),
        ] {
            let p = shoot.join(name);
            assert_eq!(l.is_file(&p), file, "{name}");
            assert_eq!(l.is_file(&p), p.is_file(), "{name}");
        }
        // Beside it; under the folder in another case; neither place.
        assert!(l.may_have_sidecar(&shoot.join("A.CR3")));
        assert!(l.may_have_sidecar(&shoot.join("B.CR3")));
        assert!(!l.may_have_sidecar(&shoot.join("C.CR3")));
        // Not listed by its exact name: looked at.
        assert!(l.may_have_sidecar(&shoot.join("c.cr3")));
        assert!(l.may_have_sidecar(&shoot.join("gone.CR3")));
        // A folder with no sidecar folder: listed and sure.
        let bare = dir.join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::write(bare.join("F.NEF"), b"x").unwrap();
        assert!(!l.may_have_sidecar(&bare.join("F.NEF")));
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
