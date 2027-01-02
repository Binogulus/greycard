//! Local-filesystem publish targets: keep an exported folder in sync
//! with a source folder of frames edited in greycard.
//!
//! A [`Target`] pairs a source folder (optionally walked recursively
//! and filtered by sidecar metadata) with a local destination folder
//! and export settings. Each target keeps a [`Manifest`] under
//! greycard's data folder (beside `collections/`) recording every
//! file it published — its source, export fingerprint
//! ([`crate::fingerprint::of`]), byte length, BLAKE3 content hash, and
//! mtime — saved atomically (with `sync_all`) after each exported frame
//! so `Ctrl+C` loses no progress.
//!
//! Overwrites follow §1024 (`OnExists::OverwriteIfChanged` with
//! `Frame::ours` / `ours_beside` populated from both the sidecar and
//! the publish manifest, scoped strictly to entries belonging to the
//! same `(source, version)`): a file in the destination is replaced in
//! place only when its size and hash prove this target wrote it for
//! this frame.
//! Removals are opt-in per target (`Target::remove`), and refuse to
//! delete anything if the source folder (or any subfolder that had
//! published files, or any symlink in the source) is missing,
//! unreadable, or empty, if the destination drive is missing or empty,
//! if a filter matches nothing, if the library index cannot be opened
//! to check moved edits, if a frame's sidecar cannot be reached or
//! read, if a replacement export failed or was canceled, or if the
//! published file was modified externally.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use greycard_render::export::{self, Format, OnExists};
use serde::{Deserialize, Serialize};

use crate::ai::{parts_left_out, parts_words};
use crate::headless::{FAILED, LEFT_OUT, Lent, WRITTEN, lent_line};
use crate::settings::Shared;
use crate::worker::{Job, Outcome, Worker};
use crate::{export_name, fingerprint, queue, sheet};

/// Schema version for `targets.json`.
pub const STORE_VERSION: u32 = 1;

/// Schema version for per-target manifest files.
pub const MANIFEST_VERSION: u32 = 1;

/// Subfolder under greycard's data folder (`<data_dir>/greycard/publish/`).
pub const DIR: &str = "publish";

/// A configured local-filesystem publish target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Unique human-friendly name (e.g. `web`, `portfolio`).
    pub name: String,
    /// Source folder containing raws and/or pictures.
    pub source: PathBuf,
    /// Destination folder where exported files are kept in sync.
    pub destination: PathBuf,
    /// Walk subfolders of `source` recursively (skipping hidden folders
    /// and symlinks to folders).
    #[serde(default)]
    pub recursive: bool,
    /// Preserve subfolder structure under `destination` when `recursive`
    /// is enabled.
    #[serde(default)]
    pub mirror_folders: bool,
    /// Delete previously published files for good (not to the trash) when
    /// their source disappears or no longer matches `filter`. Opt-in
    /// (false by default).
    #[serde(default)]
    pub remove: bool,
    /// Optional sidecar filter expression (e.g. `flag:pick rating>=3`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// Optional export preset name from `settings.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_preset: Option<String>,
    /// Optional long-edge pixel limit over the export sheet's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_edge: Option<u32>,
    /// Optional output format override (`jpeg`, `png`, `tiff`, `tiff8`, `webp`, `jxl`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Optional named version to export instead of the frame's main edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_name: Option<String>,
}

/// On-disk store of configured publish targets (`targets.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    #[serde(default = "store_version")]
    pub version: u32,
    #[serde(default)]
    pub targets: Vec<Target>,
}

fn store_version() -> u32 {
    STORE_VERSION
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            targets: Vec::new(),
        }
    }
}

/// Default publish folder: `publish/` inside greycard's data folder,
/// beside `collections/`.
pub fn default_publish_dir() -> Option<PathBuf> {
    greycard_library::Library::data_dir().map(|d| d.join(DIR))
}

/// Path to `targets.json` inside `publish_dir`.
pub fn store_path(publish_dir: &Path) -> PathBuf {
    publish_dir.join("targets.json")
}

/// Path to the store-level lock file inside `publish_dir`.
pub fn store_lock_path(publish_dir: &Path) -> PathBuf {
    publish_dir.join("targets.lock")
}

/// Path of a target's manifest file inside `publish_dir/manifests/`.
pub fn manifest_path(publish_dir: &Path, target_name: &str) -> PathBuf {
    publish_dir
        .join("manifests")
        .join(format!("{}.json", file_stem_for(target_name)))
}

/// Path of a target's exclusive lock file inside `publish_dir/manifests/`.
pub fn lock_path(publish_dir: &Path, target_name: &str) -> PathBuf {
    publish_dir
        .join("manifests")
        .join(format!("{}.lock", file_stem_for(target_name)))
}

fn file_stem_for(target_name: &str) -> String {
    let slug: String = target_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let slug = if slug.is_empty() {
        "target".to_string()
    } else {
        slug
    };
    let hash = blake3::hash(target_name.as_bytes()).to_hex();
    let short = &hash.as_str()[..8];
    format!("{slug}-{short}")
}

/// Exclusive advisory lock preventing concurrent runs or mutations on
/// the same target or store. Released automatically on drop. Lock files
/// are kept on disk (never unlinked while a lock can be contested) so
/// two processes always lock the same inode.
pub struct RunLock {
    _file: File,
}

impl RunLock {
    /// Acquire a non-blocking exclusive lock for `target_name` under
    /// `publish_dir`.
    pub fn acquire(publish_dir: &Path, target_name: &str) -> Result<Self> {
        let path = lock_path(publish_dir, target_name);
        Self::acquire_at(
            &path,
            &format!("another publish run is already running for target {target_name:?}"),
        )
    }

    /// Acquire a non-blocking exclusive lock for mutating `targets.json`.
    pub fn acquire_store(publish_dir: &Path) -> Result<Self> {
        let path = store_lock_path(publish_dir);
        Self::acquire_at(&path, "another publish command is modifying targets.json")
    }

    fn acquire_at(path: &Path, busy_msg: &str) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating publish lock folder {}", parent.display()))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .with_context(|| format!("opening publish lock {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!("{busy_msg}"),
            Err(std::fs::TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("locking {}", path.display()))
            }
        }
    }
}

/// Validate a target name: non-empty, no path separators or `..`.
pub fn validate_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    anyhow::ensure!(!trimmed.is_empty(), "publish target name cannot be empty");
    anyhow::ensure!(
        !trimmed.contains('/') && !trimmed.contains('\\') && !trimmed.contains('\0'),
        "publish target name cannot contain path separators: {trimmed:?}"
    );
    anyhow::ensure!(
        trimmed != "." && trimmed != ".." && !trimmed.contains(".."),
        "publish target name cannot contain '..': {trimmed:?}"
    );
    Ok(trimmed.to_string())
}

/// Parse a format string for `--format` / `Target::format`.
pub fn parse_format(text: &str) -> Result<Format> {
    match text.trim().to_ascii_lowercase().as_str() {
        "jpeg" | "jpg" => Ok(Format::Jpeg),
        "png" => Ok(Format::Png),
        "tiff" | "tif" | "tiff16" => Ok(Format::Tiff),
        "tiff8" => Ok(Format::Tiff8),
        "webp" => Ok(Format::WebP),
        "jxl" | "jpegxl" | "jpeg-xl" => Ok(Format::JpegXl),
        other => anyhow::bail!(
            "unknown export format {other:?}; expected one of: jpeg, png, tiff, tiff8, webp, jxl"
        ),
    }
}

/// Canonical display name for a format stored in `Target::format`.
pub fn format_key(format: Format) -> &'static str {
    match format {
        Format::Jpeg => "jpeg",
        Format::Png => "png",
        Format::Tiff => "tiff",
        Format::Tiff8 => "tiff8",
        Format::WebP => "webp",
        Format::JpegXl => "jxl",
    }
}

/// Whether two paths refer to the same folder after resolving symlinks,
/// `..`, Windows verbatim prefixes, and platform case rules.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    normalize_for_compare(a) == normalize_for_compare(b)
}

/// Validate that `destination` is neither `source` nor inside `source`,
/// so exported files can never become source frames of a later run.
pub fn validate_paths(source: &Path, destination: &Path) -> Result<()> {
    anyhow::ensure!(
        !source.as_os_str().is_empty(),
        "source folder cannot be empty"
    );
    anyhow::ensure!(
        !destination.as_os_str().is_empty(),
        "destination folder cannot be empty"
    );
    let norm_src = normalize_for_compare(source);
    let norm_dst = normalize_for_compare(destination);
    anyhow::ensure!(
        norm_src != norm_dst,
        "destination {} cannot be the same folder as source {}",
        destination.display(),
        source.display()
    );
    anyhow::ensure!(
        !norm_dst.starts_with(&norm_src),
        "destination {} cannot be inside source {}",
        destination.display(),
        source.display()
    );
    Ok(())
}

/// Normalize `path` for containment/equality comparisons by walking
/// components left-to-right and canonicalizing existing prefixes BEFORE
/// resolving `..`, so symlink-then-parent paths like `ln/../out` resolve
/// according to POSIX/OS semantics rather than lexical collapse.
fn normalize_for_compare(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut cur = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => cur.push(p.as_os_str()),
            Component::RootDir => cur.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // Canonicalize the prefix first if it exists, so a symlink
                // followed by `..` steps out of the symlink's target folder.
                if let Ok(canon) = dunce::canonicalize(&cur) {
                    cur = canon;
                }
                cur.pop();
            }
            Component::Normal(name) => {
                cur.push(name);
                if let Ok(canon) = dunce::canonicalize(&cur) {
                    cur = canon;
                }
            }
        }
    }
    if let Ok(canon) = dunce::canonicalize(&cur) {
        cur = canon;
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        PathBuf::from(cur.to_string_lossy().to_lowercase())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        cur
    }
}

/// What [`Store::add`] did with a target of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replaced {
    /// New target added.
    Added,
    /// Existing target replaced with `--force`; carries the previous
    /// target so the caller can decide whether to keep or clear its
    /// manifest.
    Replaced(Box<Target>),
}

impl Store {
    /// Load the store from `path`, returning an empty store if the file
    /// does not exist yet.
    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading publish targets {}", path.display()))?;
        let store: Self = serde_json::from_str(&text)
            .with_context(|| format!("parsing publish targets {}", path.display()))?;
        anyhow::ensure!(
            store.version <= STORE_VERSION,
            "publish targets {} is version {}, newer than this build supports ({STORE_VERSION})",
            path.display(),
            store.version
        );
        Ok(store)
    }

    /// Save the store atomically to `path`.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self).context("serializing publish targets")?;
        write_atomic(path, json.as_bytes())
            .with_context(|| format!("writing publish targets {}", path.display()))
    }

    /// Look up a target by exact name.
    pub fn get(&self, name: &str) -> Option<&Target> {
        self.targets.iter().find(|t| t.name == name)
    }

    /// Insert or replace a target. Without `force`, an existing target
    /// of the same name is rejected. Two targets with the same or nested
    /// destination folders are always refused so they cannot undo each
    /// other's work.
    pub fn add(&mut self, target: Target, force: bool) -> Result<Replaced> {
        validate_name(&target.name)?;
        validate_paths(&target.source, &target.destination)?;
        if let Some(fmt) = target.format.as_deref() {
            parse_format(fmt)?;
        }
        if let Some(filter) = target.filter.as_deref() {
            sidecar_filter(filter)?;
        }
        let new_dst = normalize_for_compare(&target.destination);
        for other in &self.targets {
            if other.name == target.name {
                continue;
            }
            let other_dst = normalize_for_compare(&other.destination);
            if new_dst == other_dst
                || new_dst.starts_with(&other_dst)
                || other_dst.starts_with(&new_dst)
            {
                anyhow::bail!(
                    "publish target {:?} already uses destination folder {}",
                    other.name,
                    other.destination.display()
                );
            }
        }
        if let Some(existing) = self.targets.iter_mut().find(|t| t.name == target.name) {
            anyhow::ensure!(
                force,
                "publish target {:?} already exists (use --force to replace it)",
                target.name
            );
            let prev = std::mem::replace(existing, target);
            Ok(Replaced::Replaced(Box::new(prev)))
        } else {
            self.targets.push(target);
            Ok(Replaced::Added)
        }
    }

    /// Remove a target by name, returning it if found.
    pub fn remove(&mut self, name: &str) -> Option<Target> {
        let idx = self.targets.iter().position(|t| t.name == name)?;
        Some(self.targets.remove(idx))
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// One exported file tracked by a target's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedEntry {
    /// Relative path of the source frame from `target.source`, using `/` separators.
    pub source: String,
    /// Optional sidecar version id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Export fingerprint (`fingerprint::of`) when published; empty when
    /// the export left something out (e.g. a missing model or look).
    pub fingerprint: String,
    /// Exported file size in bytes.
    pub bytes: u64,
    /// BLAKE3 hash of the exported file bytes.
    pub hash: String,
    /// Exported file modification time (seconds since UNIX epoch), used for
    /// fast change detection without re-reading remote/FUSE destinations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<u64>,
    /// Whether this file landed as a numbered copy beside a foreign file
    /// (for example `a-1.png` beside `a.png`), distinguishing it from a
    /// frame explicitly named `{name}-1`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub landed_beside: bool,
    /// Unix timestamp (seconds) when written.
    pub published_at: u64,
}

/// Manifest of files published by a single target.
///
/// Keys in `entries` are relative paths under `target.destination` using
/// `/` separators (e.g. `2026/IMG_0001.jpg` or `IMG_0001.jpg`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default = "manifest_version")]
    pub version: u32,
    pub target: String,
    #[serde(default)]
    pub entries: BTreeMap<String, PublishedEntry>,
}

fn manifest_version() -> u32 {
    MANIFEST_VERSION
}

impl Manifest {
    pub fn empty(target: impl Into<String>) -> Self {
        Self {
            version: MANIFEST_VERSION,
            target: target.into(),
            entries: BTreeMap::new(),
        }
    }

    pub fn load_from(path: &Path, target: &str) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::empty(target));
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading publish manifest {}", path.display()))?;
        let manifest: Self = serde_json::from_str(&text)
            .with_context(|| format!("parsing publish manifest {}", path.display()))?;
        anyhow::ensure!(
            manifest.version <= MANIFEST_VERSION,
            "publish manifest {} is version {}, newer than this build supports ({MANIFEST_VERSION})",
            path.display(),
            manifest.version
        );
        Ok(manifest)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self).context("serializing publish manifest")?;
        write_atomic(path, json.as_bytes())
            .with_context(|| format!("writing publish manifest {}", path.display()))
    }
}

/// Options controlling a publish run.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Compute and report the sync plan without exporting, deleting, or
    /// writing sidecars.
    pub dry_run: bool,
    /// Skip removing obsolete files from the destination for this run,
    /// even when `Target::remove` is enabled.
    pub no_remove: bool,
    /// Hash existing destination files with BLAKE3 instead of trusting
    /// their size and mtime. Useful for bit-for-bit verification on local
    /// disks; slow on FUSE/network mounts like rclone.
    pub verify: bool,
    /// Neither read nor write sidecars (refused on targets with a filter
    /// or version name).
    pub no_sidecars: bool,
    /// Write sidecars under `.greycard/` over the editor's setting.
    pub sidecar_folder: bool,
    /// Write `.xmp` sidecars over the editor's setting.
    pub xmp_sidecars: bool,
}

/// Whether a frame scheduled for export is new or replacing an outdated file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAction {
    Add,
    Update,
}

/// One frame scheduled for export during a publish run.
#[derive(Debug, Clone)]
pub struct PlannedFrame {
    pub action: FrameAction,
    /// Planned relative path under `target.destination` (forward slashes).
    pub rel_out: String,
    /// Previous published relative path for this `(source, version)` if it
    /// was already in the manifest (for example `a-1.png`, or `a.jpg` when
    /// the format changed to PNG).
    pub previous_rel_out: Option<String>,
    /// Relative path under `target.source` (forward slashes).
    pub rel_source: String,
    pub fingerprint: String,
    pub frame: queue::Frame,
}

/// One previously published file no longer in the desired set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRemoval {
    /// Relative path under `target.destination` (forward slashes).
    pub rel_out: String,
    /// Relative source path recorded in the manifest.
    pub source: String,
    /// Optional version id recorded in the manifest.
    pub version: Option<String>,
    /// Resolved path on disk.
    pub path: PathBuf,
    /// Whether the file still exists on disk right now.
    pub exists_on_disk: bool,
}

/// Why stale files are left untouched in a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleReason {
    /// `Target::remove` is off.
    RemoveOff,
    /// `Target::remove` is on, but `--no-remove` was passed for this run.
    NoRemoveFlag,
}

/// The complete diff between a [`Target`]'s current source state and its
/// [`Manifest`].
pub struct PublishPlan {
    pub target: Target,
    pub settings: export::Settings,
    pub preset: Option<String>,
    pub placement: Option<greycard_edit::Placement>,
    pub xmp: bool,
    pub fresh: greycard_edit_io::on_disk::Fresh,
    pub index: Option<PathBuf>,
    /// Frames to export (both [`FrameAction::Add`] and [`FrameAction::Update`]).
    pub to_export: Vec<PlannedFrame>,
    /// Relative output paths already up-to-date on disk.
    pub unchanged: Vec<String>,
    /// Previously published files scheduled for removal (empty when
    /// `target.remove` is false or `no_remove` is set).
    pub removals: Vec<PlannedRemoval>,
    /// Stale manifest entries left untouched because `target.remove` is
    /// false or `--no-remove` was passed.
    pub stale_kept: Vec<PlannedRemoval>,
    /// Why `stale_kept` is kept, when non-empty.
    pub stale_reason: Option<StaleReason>,
    /// Frames that could not be planned (unreachable or unreadable sidecar,
    /// edit waiting to follow a moved frame, or masks waiting on an
    /// unreachable raw shape). Each fails the run, and its published file
    /// is never removed.
    pub unready: Vec<(String, String)>,
    /// Frames skipped because they lack the requested `version_name`.
    pub no_version: Vec<PathBuf>,
    /// Frames excluded by `target.filter`.
    pub filtered: Vec<PathBuf>,
}

impl PublishPlan {
    pub fn add_count(&self) -> usize {
        self.to_export
            .iter()
            .filter(|f| f.action == FrameAction::Add)
            .count()
    }

    pub fn update_count(&self) -> usize {
        self.to_export
            .iter()
            .filter(|f| f.action == FrameAction::Update)
            .count()
    }

    pub fn is_up_to_date(&self) -> bool {
        self.to_export.is_empty() && self.removals.is_empty() && self.unready.is_empty()
    }
}

/// Result of executing (or dry-running) a [`PublishPlan`].
#[derive(Debug, Clone, Default)]
pub struct PublishOutcome {
    pub target: String,
    pub dry_run: bool,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    /// Stale files left on disk because they were modified outside greycard.
    pub left_on_disk: usize,
    pub left_out: usize,
    pub no_version: usize,
    pub canceled: usize,
    pub failed: Vec<(String, String)>,
    pub line: String,
}

impl PublishOutcome {
    pub fn succeeded(&self) -> bool {
        self.failed.is_empty() && self.canceled == 0
    }

    pub fn code(&self) -> u8 {
        if !self.succeeded() {
            FAILED
        } else if self.left_out > 0 || self.no_version > 0 {
            LEFT_OUT
        } else {
            WRITTEN
        }
    }
}

/// Build the sync plan for `target` against `manifest` without modifying
/// the destination folder, sidecars, or manifest.
pub fn plan(
    target: &Target,
    manifest: &Manifest,
    remembered: &Shared,
    opts: &RunOptions,
    index: Option<PathBuf>,
) -> Result<PublishPlan> {
    validate_name(&target.name)?;
    validate_paths(&target.source, &target.destination)?;
    anyhow::ensure!(
        target.source.is_dir(),
        "publish source is not a folder: {}",
        target.source.display()
    );
    if target.filter.is_some() {
        anyhow::ensure!(
            !opts.no_sidecars,
            "--no-sidecars cannot be used on target {:?} because it has a filter",
            target.name
        );
    }
    if target.version_name.is_some() {
        anyhow::ensure!(
            !opts.no_sidecars,
            "--no-sidecars cannot be used on target {:?} because it selects a version",
            target.name
        );
    }

    // Guard against an unmounted destination drive: if the manifest already
    // tracks published files, require the destination folder to exist, be
    // readable, and still contain at least one tracked file. Checking for a
    // tracked file rather than any directory entry stops a stray file (like
    // `.DS_Store` or a mount-point marker) from bypassing the guard.
    if !manifest.entries.is_empty() {
        anyhow::ensure!(
            target.destination.is_dir(),
            "destination folder {} is missing while {} published files are tracked \
             (is the drive mounted?)",
            target.destination.display(),
            manifest.entries.len()
        );
        let _ = std::fs::read_dir(&target.destination).with_context(|| {
            format!(
                "reading destination folder {}",
                target.destination.display()
            )
        })?;
        let any_tracked_present = manifest
            .entries
            .keys()
            .any(|rel| target.destination.join(rel).exists());
        anyhow::ensure!(
            any_tracked_present,
            "none of the {} tracked files exist in destination folder {} \
             (is the drive mounted? If you cleared the destination on purpose, \
              run `greycard publish remove` and `greycard publish add` to reset tracking)",
            manifest.entries.len(),
            target.destination.display()
        );
    }

    let filter = target.filter.as_deref().map(sidecar_filter).transpose()?;
    // The preset's `If file exists` choice is ignored; publish always runs
    // under `OverwriteIfChanged` (§1024).
    let (sheet, chosen) = remembered.opening_sheet(
        target.export_preset.as_deref(),
        target.long_edge,
        Some(OnExists::OverwriteIfChanged),
    )?;
    let mut sheet_settings = sheet.settings();
    if let Some(fmt_str) = target.format.as_deref() {
        sheet_settings.format = parse_format(fmt_str)?;
    }
    sheet_settings.space.check()?;
    let rights = if sheet_settings.metadata == export::Metadata::None {
        export::Rights::default()
    } else {
        remembered.rights()
    };
    let settings = export::Settings {
        rights,
        ..sheet_settings
    };
    let preset_name = chosen
        .filter(|n| !sheet::reserved(n))
        .and_then(|n| sheet::find(&remembered.export_presets, &n))
        .filter(|p| p.sheet.same(&sheet) && target.format.is_none())
        .map(|p| p.name.clone());

    let use_sidecars = !opts.no_sidecars;
    let placement = if opts.sidecar_folder || remembered.sidecars_in_folder {
        greycard_edit::Placement::Folder
    } else {
        greycard_edit::Placement::Beside
    };

    let files = discover_files(&target.source, target.recursive, remembered.jpegs_apart)
        .with_context(|| format!("reading publish source {}", target.source.display()))?;

    // Guard against an unmounted or unplugged drive whose mount point is an
    // empty folder: if we already have published files in the manifest and
    // the source suddenly yields zero frames, refuse to remove anything.
    if target.remove && !opts.no_remove && files.is_empty() && !manifest.entries.is_empty() {
        anyhow::bail!(
            "publish source {} is empty while {} published files are tracked \
             (is the drive mounted?); refusing to remove anything",
            target.source.display(),
            manifest.entries.len()
        );
    }

    // Guard against a subfolder of the source being unmounted or suddenly
    // empty while the manifest still tracks published files from it.
    if target.recursive && target.remove && !opts.no_remove && !manifest.entries.is_empty() {
        check_manifest_subfolders(&target.source, &files, manifest)?;
    }

    // Fail closed if the library index exists but cannot be opened, because
    // skipping the `owed_from` check could hide moved edits and trigger
    // removals under a filter.
    let library = match index.as_deref() {
        Some(p) if use_sidecars && p.is_file() => Some(
            greycard_library::Library::open_read_only(p).with_context(|| {
                format!("opening library index {} to check moved edits", p.display())
            })?,
        ),
        _ => None,
    };

    struct Candidate {
        frame: queue::Frame,
        sidecar: greycard_edit::Sidecar,
        rel_source: String,
        rel_dir: PathBuf,
    }

    let mut candidates = Vec::new();
    let mut unready = Vec::new();
    let mut protected_sources: HashSet<String> = HashSet::new();
    let mut seen_sources: HashSet<String> = HashSet::new();
    let mut no_version = Vec::new();
    let mut filtered = Vec::new();

    let presets = greycard_edit::preset::Store::user();
    let fresh = remembered.fresh(presets.as_ref());

    for source in files {
        let rel_path = source
            .strip_prefix(&target.source)
            .unwrap_or(&source)
            .to_path_buf();
        let rel_source = path_to_slash(&rel_path);
        seen_sources.insert(rel_source.clone());

        // Look before reading, matching `greycard export`: a shut `.greycard`
        // folder or an edit still waiting to follow a moved frame is not a
        // frame with no sidecar.
        let looked = if use_sidecars {
            greycard_edit::Sidecar::look(&source).map(|found| found.is_some())
        } else {
            Ok(false)
        };
        let owed = match (&looked, &library) {
            (Ok(false), Some(library)) => library.owed_from(&source),
            _ => Ok(None),
        };
        let (mut sidecar, unread) = match (looked, owed) {
            (Err(e), _) => (greycard_edit::Sidecar::default(), Some(e.to_string())),
            (Ok(_), Err(e)) => (
                greycard_edit::Sidecar::default(),
                Some(format!("could not check moved edits: {e}")),
            ),
            (Ok(_), Ok(Some(from))) => (
                greycard_edit::Sidecar::default(),
                Some(format!("it is still to follow from {}", from.display())),
            ),
            (Ok(found), Ok(None)) if use_sidecars => {
                // Always read without writing `.gcd` during planning, so
                // `status` and `--dry-run` (and Lightroom XMP reads) never
                // modify the source folder.
                let (sc, trouble) = greycard_edit_io::on_disk::read_sidecar_fresh(
                    &source,
                    &fresh,
                    greycard_edit_io::on_disk::frame_shape,
                    greycard_edit_io::on_disk::Lift::Read,
                );
                (sc, unread_of(found, trouble))
            }
            (Ok(_), Ok(None)) => (
                greycard_edit_io::on_disk::fresh_sidecar_lifted(
                    &source,
                    &fresh,
                    greycard_edit_io::on_disk::Lift::Read,
                ),
                None,
            ),
        };
        if let Some(reason) = unread {
            // An unreachable or unreadable sidecar is never treated as a frame
            // that stopped matching: fail the frame and protect its published
            // output from removal.
            let why = format!(
                "{}: sidecar could not be read: {reason}",
                greycard_edit_io::on_disk::file_name(&source)
            );
            tracing::error!("{why}");
            unready.push((source.display().to_string(), why));
            protected_sources.insert(rel_source);
            continue;
        }

        if let Some(filter) = &filter
            && !passes(filter, &source, &sidecar.meta)
        {
            filtered.push(source);
            continue;
        }

        let frame_version = match &target.version_name {
            None => None,
            Some(name) => {
                let matching: Vec<_> = sidecar
                    .versions
                    .iter()
                    .filter(|v| v.name == *name)
                    .collect();
                if matching.is_empty() {
                    no_version.push(source);
                    continue;
                }
                Some(queue::Version {
                    id: matching[0].id.clone(),
                    name: matching[0].name.clone(),
                })
            }
        };

        greycard_edit_io::on_disk::migrate_from_file(
            &mut sidecar,
            &source,
            greycard_edit_io::on_disk::frame_shape,
        );
        let version_id = frame_version.as_ref().map(|v| v.id.as_str());
        let line = sidecar
            .line(version_id)
            .expect("the version was found in this sidecar above");
        let Some(edit) = line.ready() else {
            let why = format!(
                "{}: its masks cannot be placed until its raw is reachable",
                greycard_edit_io::on_disk::file_name(&source)
            );
            unready.push((source.display().to_string(), why));
            protected_sources.insert(rel_source);
            continue;
        };
        let raw = !greycard_core::picture::is_picture_path(&source);
        let seed = raw && greycard_edit_io::on_disk::line_never_developed(line);

        let rel_dir = if target.recursive && target.mirror_folders {
            rel_path.parent().map(Path::to_path_buf).unwrap_or_default()
        } else {
            PathBuf::new()
        };

        let mut frame = queue::Frame {
            source,
            edit: edit.clone(),
            version: frame_version,
            turn: sidecar.turn,
            time_shift: sidecar.meta.time_shift,
            said: Box::new(export::said_of(&sidecar.meta)),
            read_position: use_sidecars,
            seed_blend: seed,
            ours: None,
            ours_beside: Vec::new(),
            out: PathBuf::new(),
            moved_from: None,
        };
        frame.take_position();
        // Position is already loaded into `said`; keep `read_position` false
        // so the worker does not re-read XMP or diverge from the planned fingerprint.
        frame.read_position = false;

        candidates.push(Candidate {
            frame,
            sidecar,
            rel_source,
            rel_dir,
        });
    }

    // If a filter or version name left out every readable frame in the source,
    // stop with an error (even when another frame was unready) and remove
    // nothing.
    let left = filtered.len() + no_version.len();
    if candidates.is_empty() && left > 0 {
        let by_filter = target.filter.as_deref().filter(|_| !filtered.is_empty());
        let by_version = target
            .version_name
            .as_deref()
            .filter(|_| !no_version.is_empty());
        let what = match (by_filter, by_version) {
            (Some(f), Some(n)) => {
                format!("passes the filter '{f}' and has a version named {n}")
            }
            (Some(f), None) => format!("passes the filter '{f}'"),
            (None, Some(n)) => format!("has a version named {n}"),
            (None, None) => unreachable!("a frame was left out for one of the two"),
        };
        anyhow::bail!("none of the {} {what}", queue::frames(left));
    }

    // Compute stems using the sheet's Name, with `{folder}` resolved from
    // the library's roots just like `greycard export`.
    let shots = export_name::wants_shot(&sheet.name);
    let titles = export_name::wants_title(&sheet.name);
    let roots = export_name::wants_folder(&sheet.name)
        .then(|| library_roots(index.as_deref()))
        .transpose()?;
    let mut folders: HashMap<&Path, String> = HashMap::new();
    let named: Vec<_> = candidates
        .iter()
        .map(|c| export_name::Frame {
            source: c.frame.source.clone(),
            shot: shots.then(|| export_name::read_shot(&c.frame.source)),
            shift: c.frame.time_shift,
            title: if titles {
                c.sidecar.meta.title.clone()
            } else {
                String::new()
            },
            folder: roots.as_ref().map_or_else(String::new, |roots| {
                let dir = c
                    .frame
                    .source
                    .parent()
                    .filter(|d| !d.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                folders
                    .entry(dir)
                    .or_insert_with(|| export_name::folder_of(roots, dir))
                    .clone()
            }),
        })
        .collect();
    let (stems, problem) = export_name::stems(&sheet.name, &named);
    if let Some(problem) = problem {
        tracing::warn!("{problem}");
    }

    // Assign deterministic destination paths and check for collisions.
    let ext = settings.format.extension();
    let mut seen_lower: BTreeMap<String, String> = BTreeMap::new();
    let mut resolved: Vec<(Candidate, String)> = Vec::with_capacity(candidates.len());

    for (idx, mut cand) in candidates.into_iter().enumerate() {
        let raw_stem = stems.get(idx).cloned().unwrap_or_else(|| {
            cand.frame
                .source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "export".into())
        });
        let (pattern_dirs, file_stem) = match raw_stem.rsplit_once('/') {
            Some((dirs, name)) => (dirs, name.to_string()),
            None => ("", raw_stem),
        };
        let file_stem = match &cand.frame.version {
            Some(v) => format!("{file_stem}-{}", crate::naming::safe(&v.name)),
            None => file_stem,
        };
        let mut rel_out_path = cand.rel_dir.clone();
        if !pattern_dirs.is_empty() {
            rel_out_path.extend(pattern_dirs.split('/').filter(|s| !s.is_empty()));
        }
        rel_out_path.push(format!("{file_stem}.{ext}"));

        let rel_out = path_to_slash(&rel_out_path);
        let lower = rel_out.to_lowercase();
        if let Some(prev_src) = seen_lower.insert(lower, cand.rel_source.clone()) {
            anyhow::bail!(
                "two frames map to the same published file {rel_out:?}: {prev_src} and {} \
                 (enable --recursive without --flat, or adjust the export Name)",
                cand.rel_source
            );
        }
        cand.frame.out = target.destination.join(&rel_out_path);
        resolved.push((cand, rel_out));
    }

    // Index existing manifest entries by `(source, version)` so a frame that
    // previously landed beside a foreign file (e.g. `a-1.png` beside `a.png`)
    // is recognized as the same frame rather than removed as stale.
    let mut by_source: HashMap<(String, Option<String>), Vec<String>> = HashMap::new();
    for (rel_out, entry) in &manifest.entries {
        by_source
            .entry((entry.source.clone(), entry.version.clone()))
            .or_default()
            .push(rel_out.clone());
    }

    // Build a prototype `queue::Set` so `fingerprint::of` matches the worker's
    // computation byte-for-byte.
    let proto_set = queue::Set::new(
        resolved.len(),
        Some(target.destination.clone()),
        settings.clone(),
        OnExists::OverwriteIfChanged,
    )
    .with_preset(preset_name.clone());
    let lenses = crate::edited_pictures::lens_database();

    let mut to_export = Vec::new();
    let mut unchanged = Vec::new();
    let mut kept_manifest_keys: BTreeSet<String> = BTreeSet::new();

    tracing::info!(
        "publish {}: checking {} frames against manifest{}",
        target.name,
        resolved.len(),
        if opts.verify {
            " (verifying hashes)"
        } else {
            ""
        }
    );
    for (mut cand, rel_out) in resolved {
        let fp = fingerprint::of(&proto_set, &cand.frame, lenses.as_deref());
        let version_owned = cand.frame.version.as_ref().map(|v| v.id.clone());
        let source_entries = by_source
            .get(&(cand.rel_source.clone(), version_owned.clone()))
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        // Keep any numbered copy belonging to this frame that landed beside
        // a foreign file so a later run never schedules it for removal.
        let beside_keys: Vec<&str> = source_entries
            .iter()
            .filter(|k| {
                manifest
                    .entries
                    .get(k.as_str())
                    .is_some_and(|e| e.landed_beside && is_numbered_beside(k, &rel_out))
            })
            .map(String::as_str)
            .collect();
        for k in &beside_keys {
            kept_manifest_keys.insert((*k).to_string());
        }

        // Check if this frame already has an up-to-date file on disk, either
        // at `rel_out` (owned by THIS source+version!) or at one of its
        // `landed_beside` numbered copies (e.g. `a-1.png`).
        let exact_owned = manifest
            .entries
            .get(&rel_out)
            .filter(|e| e.source == cand.rel_source && e.version == version_owned);
        let unchanged_key: Option<&str> = if let Some(entry) = exact_owned
            && !entry.fingerprint.is_empty()
            && entry.fingerprint == fp
            && output_matches(&cand.frame.out, entry, opts.verify)
        {
            Some(rel_out.as_str())
        } else {
            beside_keys.iter().copied().find(|k| {
                manifest.entries.get(*k).is_some_and(|entry| {
                    !entry.fingerprint.is_empty()
                        && entry.fingerprint == fp
                        && output_matches(
                            &target.destination.join(Path::new(k)),
                            entry,
                            opts.verify,
                        )
                })
            })
        };

        if let Some(key) = unchanged_key {
            kept_manifest_keys.insert(key.to_string());
            unchanged.push(key.to_string());
            continue;
        }

        // Populate §1024 ownership claims from both the sidecar and this
        // target's manifest — strictly scoped to entries belonging to THIS
        // `(source, version)` so one frame can never overwrite another
        // frame's published file.
        let version_id = cand.frame.version.as_ref().map(|v| v.id.as_str());
        let (mut ours, mut ours_beside) = queue::claims(
            &cand.sidecar,
            version_id,
            &cand.frame.out,
            cand.frame.moved_from.as_deref(),
            OnExists::OverwriteIfChanged,
        );
        if let Some(entry) = exact_owned {
            merge_manifest_claim(&mut ours, &cand.frame.out, entry);
        }
        for k in &beside_keys {
            if let Some(entry) = manifest.entries.get(*k) {
                let beside_path = target.destination.join(Path::new(k));
                merge_manifest_beside(&mut ours_beside, &beside_path, entry);
            }
        }
        cand.frame.ours = ours;
        cand.frame.ours_beside = ours_beside;

        let previous_rel_out: Option<String> = if exact_owned.is_some() {
            Some(rel_out.clone())
        } else if let Some(k) = beside_keys.first() {
            Some((*k).to_string())
        } else {
            source_entries.first().cloned()
        };

        let action = if previous_rel_out.is_some() {
            FrameAction::Update
        } else {
            FrameAction::Add
        };
        if exact_owned.is_some() {
            kept_manifest_keys.insert(rel_out.clone());
        }
        to_export.push(PlannedFrame {
            action,
            rel_out,
            previous_rel_out,
            rel_source: cand.rel_source,
            fingerprint: fp,
            frame: cand.frame,
        });
    }

    let mut removals = Vec::new();
    let mut stale_kept = Vec::new();
    let do_remove = target.remove && !opts.no_remove;
    for (rel_out, entry) in &manifest.entries {
        if kept_manifest_keys.contains(rel_out) || protected_sources.contains(&entry.source) {
            continue;
        }
        // If `list_files` did not return this source (e.g. a flaky network or
        // FUSE stat error that `list_files` skipped, or a JPEG paired under a
        // raw), only allow removal when `symlink_metadata` confirms `NotFound`.
        if !seen_sources.contains(&entry.source) {
            let src_path = target.source.join(Path::new(&entry.source));
            match std::fs::symlink_metadata(&src_path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    protected_sources.insert(entry.source.clone());
                    unready.push((
                        entry.source.clone(),
                        format!("could not verify source is gone: {e}"),
                    ));
                    continue;
                }
                Ok(_) => {
                    // Source file still exists on disk even though `list_files`
                    // did not list it (for instance a JPEG now paired under a
                    // raw); err on the safe side and keep the published file.
                    continue;
                }
            }
        }
        let path = target.destination.join(Path::new(rel_out));
        let exists_on_disk = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        let item = PlannedRemoval {
            rel_out: rel_out.clone(),
            source: entry.source.clone(),
            version: entry.version.clone(),
            path,
            exists_on_disk,
        };
        if do_remove {
            removals.push(item);
        } else {
            stale_kept.push(item);
        }
    }

    let stale_reason = (!stale_kept.is_empty()).then_some(if target.remove {
        StaleReason::NoRemoveFlag
    } else {
        StaleReason::RemoveOff
    });

    Ok(PublishPlan {
        target: target.clone(),
        settings,
        preset: preset_name,
        placement: use_sidecars.then_some(placement),
        xmp: opts.xmp_sidecars || remembered.xmp_sidecars,
        fresh,
        index,
        to_export,
        unchanged,
        removals,
        stale_kept,
        stale_reason,
        unready,
        no_version,
        filtered,
    })
}

/// Check that every subfolder of `source` that previously produced
/// manifest entries still exists and still contains at least one frame,
/// so an unmounted subfolder that looks empty never causes mass removal.
fn check_manifest_subfolders(source: &Path, files: &[PathBuf], manifest: &Manifest) -> Result<()> {
    let mut expected_subs: BTreeMap<String, usize> = BTreeMap::new();
    for entry in manifest.entries.values() {
        if let Some((sub, _)) = entry.source.rsplit_once('/') {
            *expected_subs.entry(sub.to_string()).or_default() += 1;
        }
    }
    if expected_subs.is_empty() {
        return Ok(());
    }
    let mut seen_subs: HashSet<String> = HashSet::new();
    for file in files {
        let rel = file.strip_prefix(source).unwrap_or(file);
        let slash = path_to_slash(rel);
        let mut cur = slash.as_str();
        while let Some((parent, _)) = cur.rsplit_once('/') {
            seen_subs.insert(parent.to_string());
            cur = parent;
        }
    }
    for (sub, count) in expected_subs {
        let sub_path = source.join(Path::new(&sub));
        if !sub_path.is_dir() || !seen_subs.contains(&sub) {
            anyhow::bail!(
                "source subfolder {} is missing or empty while {} published files come from it \
                 (is the drive mounted?); refusing to remove anything",
                sub_path.display(),
                count
            );
        }
    }
    Ok(())
}

/// The library's roots, which an export's `{folder}` is read under: none
/// with no library. A roots file that is there and will not read stops
/// the run, matching `greycard export`.
fn library_roots(index: Option<&Path>) -> Result<greycard_library::Roots> {
    let Some(index) = index else {
        return Ok(greycard_library::Roots::default());
    };
    let path = greycard_library::Roots::path_beside(index);
    greycard_library::Roots::look(&path)
        .with_context(|| format!("the library's roots, for {{folder}}: {}", path.display()))?
        .with_context(|| {
            format!(
                "{}: not a roots file, and {{folder}} needs it",
                path.display()
            )
        })
}

/// Why a frame's sidecar was not read, none when it was or there is none.
fn unread_of(found: bool, trouble: Option<greycard_edit_io::on_disk::Trouble>) -> Option<String> {
    use greycard_edit_io::on_disk::Trouble;
    match trouble {
        Some(Trouble::Unreadable(e)) => Some(e),
        Some(Trouble::Missing) if found => Some("found, then out of reach".into()),
        Some(Trouble::Missing) | None => None,
    }
}

/// Whether `candidate` is a numbered copy beside `planned` (same folder,
/// same extension, stem `<planned_stem>-<N>`).
fn is_numbered_beside(candidate: &str, planned: &str) -> bool {
    if candidate == planned {
        return false;
    }
    let cand_path = Path::new(candidate);
    let plan_path = Path::new(planned);
    if cand_path.parent() != plan_path.parent() {
        return false;
    }
    let (Some(c_ext), Some(p_ext)) = (cand_path.extension(), plan_path.extension()) else {
        return false;
    };
    if !c_ext.eq_ignore_ascii_case(p_ext) {
        return false;
    }
    let (Some(c_stem), Some(p_stem)) = (
        cand_path.file_stem().and_then(|s| s.to_str()),
        plan_path.file_stem().and_then(|s| s.to_str()),
    ) else {
        return false;
    };
    let Some((base, num)) = c_stem.rsplit_once('-') else {
        return false;
    };
    base.eq_ignore_ascii_case(p_stem) && num.parse::<u32>().is_ok()
}

/// Merge this target's manifest record into `ours` when the file on disk
/// has the expected byte length, so §1024's worker can verify its hash and
/// replace it in place even when `--no-sidecars` was used.
fn merge_manifest_claim(ours: &mut Option<queue::Ours>, out: &Path, entry: &PublishedEntry) {
    let Some(written) = manifest_written(out, entry) else {
        return;
    };
    match ours {
        Some(existing) if existing.bytes == entry.bytes => {
            if !existing.written.contains(&written) {
                existing.written.push(written);
            }
        }
        _ => {
            *ours = Some(queue::Ours {
                bytes: entry.bytes,
                written: vec![written],
            });
        }
    }
}

fn merge_manifest_beside(
    ours_beside: &mut Vec<(PathBuf, queue::Ours)>,
    beside_path: &Path,
    entry: &PublishedEntry,
) {
    let Some(written) = manifest_written(beside_path, entry) else {
        return;
    };
    if let Some((_, existing)) = ours_beside.iter_mut().find(|(p, _)| p == beside_path)
        && existing.bytes == entry.bytes
    {
        if !existing.written.contains(&written) {
            existing.written.push(written);
        }
        return;
    }
    ours_beside.push((
        beside_path.to_path_buf(),
        queue::Ours {
            bytes: entry.bytes,
            written: vec![written],
        },
    ));
}

fn manifest_written(path: &Path, entry: &PublishedEntry) -> Option<queue::Written> {
    if entry.hash.is_empty() {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() != entry.bytes {
        return None;
    }
    Some(queue::Written {
        hash: entry.hash.clone(),
        fingerprint: (!entry.fingerprint.is_empty()).then(|| entry.fingerprint.clone()),
    })
}

fn path_match_key(rel: &str) -> String {
    #[cfg(any(windows, target_os = "macos"))]
    {
        rel.to_lowercase()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        rel.to_string()
    }
}

/// Execute `plan`, updating `manifest` in memory and saving it atomically
/// to `manifest_file` after each exported frame and after removals so
/// `Ctrl+C` loses no progress. When `opts.dry_run` is true, nothing is
/// written or deleted.
pub fn run(
    plan: PublishPlan,
    manifest: &mut Manifest,
    manifest_file: Option<&Path>,
    opts: &RunOptions,
    lent: Lent,
) -> PublishOutcome {
    let target_name = plan.target.name.clone();
    let unchanged = plan.unchanged.len();
    let no_version = plan.no_version.len();
    let mut failed = plan.unready.clone();

    if let Some(version_name) = &plan.target.version_name {
        for path in &plan.no_version {
            eprintln!(
                "{}: no version named {version_name}, left out",
                greycard_edit_io::on_disk::file_name(path)
            );
        }
    }

    if opts.dry_run {
        let added = plan.add_count();
        let updated = plan.update_count();
        let removed = plan.removals.len();
        let line = summary_line(
            &target_name,
            true,
            added,
            updated,
            unchanged,
            removed,
            0,
            &failed,
        );
        return PublishOutcome {
            target: target_name,
            dry_run: true,
            added,
            updated,
            unchanged,
            removed,
            left_on_disk: 0,
            left_out: 0,
            no_version,
            canceled: 0,
            failed,
            line,
        };
    }

    let mut added = 0usize;
    let mut updated = 0usize;
    let mut removed = 0usize;
    let mut left_on_disk = 0usize;
    let mut left_out = 0usize;
    let mut canceled = 0usize;

    // Paths written or passed over by this run (case-folded on case-insensitive
    // platforms): guaranteed never removed.
    let mut kept_paths: HashSet<String> =
        plan.unchanged.iter().map(|p| path_match_key(p)).collect();
    // Relative source paths that failed or were canceled: any older published
    // file for these sources (regardless of version) must be kept on disk.
    let mut failed_sources: HashSet<String> = HashSet::new();

    if !plan.to_export.is_empty()
        && let Err(e) = std::fs::create_dir_all(&plan.target.destination)
    {
        failed.push((plan.target.destination.display().to_string(), e.to_string()));
        for pf in &plan.to_export {
            failed_sources.insert(pf.rel_source.clone());
        }
        let line = summary_line(
            &target_name,
            false,
            added,
            updated,
            unchanged,
            removed,
            left_on_disk,
            &failed,
        );
        return PublishOutcome {
            target: target_name,
            dry_run: false,
            added,
            updated,
            unchanged,
            removed,
            left_on_disk,
            left_out,
            no_version,
            canceled,
            failed,
            line,
        };
    }

    // Prepare destination subfolders per frame so one unready frame or one
    // subfolder error never cancels unrelated exports (and every skipped
    // frame is recorded in `failed_sources` so its old file is kept).
    let mut to_export = Vec::with_capacity(plan.to_export.len());
    for pf in plan.to_export {
        if let Some(parent) = pf.frame.out.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            failed.push((parent.display().to_string(), e.to_string()));
            failed_sources.insert(pf.rel_source.clone());
            continue;
        }
        to_export.push(pf);
    }

    if !to_export.is_empty() {
        tracing::info!("{}", lent_line(&lent));
        let total = to_export.len();
        struct Meta {
            action: FrameAction,
            rel_out: String,
            previous_rel_out: Option<String>,
            rel_source: String,
            fingerprint: String,
            source_display: String,
        }
        let meta: Vec<Meta> = to_export
            .iter()
            .map(|pf| Meta {
                action: pf.action,
                rel_out: pf.rel_out.clone(),
                previous_rel_out: pf.previous_rel_out.clone(),
                rel_source: pf.rel_source.clone(),
                fingerprint: pf.fingerprint.clone(),
                source_display: pf.frame.source.display().to_string(),
            })
            .collect();
        let frames: Vec<queue::Frame> = to_export.into_iter().map(|pf| pf.frame).collect();
        let set = Arc::new(
            queue::Set::new(
                total,
                Some(plan.target.destination.clone()),
                plan.settings,
                OnExists::OverwriteIfChanged,
            )
            .with_preset(plan.preset),
        );

        let (tx, rx) = std::sync::mpsc::channel();
        let worker = Worker::headless(move |outcome| {
            let _ = tx.send(outcome);
        });
        if let Ok(ctx) = lent {
            worker.set_context(ctx);
        }
        worker.send(Job::ExportSet {
            set: set.clone(),
            frames,
        });

        let archive_roots = plan.index.filter(|p| p.is_file()).and_then(|index| {
            let roots =
                greycard_library::Roots::load(&greycard_library::Roots::path_beside(&index))
                    .ok()?;
            (!roots.archives().is_empty()).then_some((index, roots))
        });

        let mut finished_indices: HashSet<usize> = HashSet::new();
        let mut set_done = false;

        loop {
            let outcome = match rx.recv_timeout(std::time::Duration::from_secs(1)) {
                Ok(outcome) => outcome,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if worker.running() => continue,
                Err(_) => break,
            };
            match outcome {
                Outcome::SetFrameStarted { index, name, .. } => {
                    tracing::info!("{}", queue::progress_line(index, total, &name));
                }
                Outcome::SetFrameDone {
                    index,
                    source,
                    edit,
                    version,
                    done,
                    ..
                } => {
                    finished_indices.insert(index);
                    let m = &meta[index];
                    match done {
                        queue::Done::Exported {
                            path,
                            seconds,
                            note,
                            left_out: missing,
                            proof,
                        } => {
                            tracing::info!(
                                "published {} of {total}: {} in {seconds:.2} s",
                                index + 1,
                                path.display()
                            );
                            if let Some(note) = note {
                                tracing::warn!("published {}: {note}", path.display());
                            }
                            for item in &missing {
                                tracing::warn!("{}: {item}", source.display());
                            }
                            if !missing.is_empty() {
                                left_out += 1;
                                let (asks, nobody) = parts_left_out(&missing);
                                if asks + nobody > 0 {
                                    tracing::warn!(
                                        "{}: {}",
                                        source.display(),
                                        parts_words(true, (asks, nobody))
                                    );
                                }
                            }
                            let actual_rel_out = path
                                .strip_prefix(&plan.target.destination)
                                .map(path_to_slash)
                                .unwrap_or_else(|_| m.rel_out.clone());
                            let landed_beside = actual_rel_out != m.rel_out
                                && is_numbered_beside(&actual_rel_out, &m.rel_out);
                            kept_paths.insert(path_match_key(&actual_rel_out));
                            match m.action {
                                FrameAction::Add => added += 1,
                                FrameAction::Update => updated += 1,
                            }
                            let ts = now_secs();
                            let (bytes, hash) = match (proof.bytes, proof.hash.clone()) {
                                (Some(b), Some(h)) => (b, h),
                                _ => queue::hash_file(&path).unwrap_or_else(|_| (0, String::new())),
                            };
                            let mtime = std::fs::metadata(&path).ok().and_then(|m| file_mtime(&m));
                            // If this frame landed beside a modified previous
                            // file (e.g. `a.png` modified externally, landed
                            // as `a-1.png`), stop tracking the old `a.png` so
                            // future runs track `a-1.png` cleanly.
                            if let Some(prev) = &m.previous_rel_out
                                && prev != &actual_rel_out
                                && (prev == &m.rel_out || is_numbered_beside(prev, &m.rel_out))
                            {
                                manifest.entries.remove(prev);
                            }
                            manifest.entries.insert(
                                actual_rel_out,
                                PublishedEntry {
                                    source: m.rel_source.clone(),
                                    version: version.clone(),
                                    fingerprint: proof.fingerprint.clone().unwrap_or_default(),
                                    bytes,
                                    hash,
                                    mtime,
                                    landed_beside,
                                    published_at: ts,
                                },
                            );
                            if let Some(mpath) = manifest_file
                                && let Err(e) = manifest.save_to(mpath)
                            {
                                failed.push((mpath.display().to_string(), e.to_string()));
                            }
                            if let Some(placement) = plan.placement {
                                let exported = proof.record(&path, set.preset.clone(), ts);
                                if greycard_library::export_record::record_export_on_disk(
                                    &source,
                                    &edit,
                                    version.as_deref(),
                                    exported,
                                    placement,
                                    plan.xmp,
                                    greycard_edit_io::on_disk::frame_shape,
                                    std::slice::from_ref(&plan.fresh),
                                ) && let Some((index, roots)) = archive_roots.as_ref()
                                {
                                    greycard_library::sync_note::note_disk_save(
                                        index, roots, &source,
                                    );
                                }
                            }
                        }
                        queue::Done::Skipped { path } => {
                            let actual_rel_out = path
                                .strip_prefix(&plan.target.destination)
                                .map(path_to_slash)
                                .unwrap_or_else(|_| m.rel_out.clone());
                            let landed_beside = actual_rel_out != m.rel_out
                                && is_numbered_beside(&actual_rel_out, &m.rel_out);
                            kept_paths.insert(path_match_key(&actual_rel_out));
                            // Re-enter the manifest if this file was already
                            // current on disk (e.g. after an interrupted run
                            // between writing the file and saving the manifest).
                            if !manifest.entries.contains_key(&actual_rel_out)
                                && let Ok((bytes, hash)) = queue::hash_file(&path)
                            {
                                let mtime =
                                    std::fs::metadata(&path).ok().and_then(|m| file_mtime(&m));
                                manifest.entries.insert(
                                    actual_rel_out,
                                    PublishedEntry {
                                        source: m.rel_source.clone(),
                                        version: version.clone(),
                                        fingerprint: m.fingerprint.clone(),
                                        bytes,
                                        hash,
                                        mtime,
                                        landed_beside,
                                        published_at: now_secs(),
                                    },
                                );
                                if let Some(mpath) = manifest_file
                                    && let Err(e) = manifest.save_to(mpath)
                                {
                                    failed.push((mpath.display().to_string(), e.to_string()));
                                }
                            }
                        }
                        queue::Done::Failed { message } => {
                            failed.push((source.display().to_string(), message));
                            failed_sources.insert(m.rel_source.clone());
                        }
                        queue::Done::Canceled => {
                            canceled += 1;
                            failed_sources.insert(m.rel_source.clone());
                        }
                    }
                }
                Outcome::SetDone { .. } => {
                    set_done = true;
                    break;
                }
                _ => {}
            }
        }
        worker.stop();

        // If the worker stopped before completing every frame, record all
        // unfinished frames as failed so the run never exits 0 and never
        // removes their older published files.
        if !set_done || finished_indices.len() < total {
            for (idx, m) in meta.iter().enumerate() {
                if !finished_indices.contains(&idx) {
                    failed.push((
                        m.source_display.clone(),
                        "export stopped before this frame finished".into(),
                    ));
                    failed_sources.insert(m.rel_source.clone());
                }
            }
        }
    }

    if plan.target.remove && !opts.no_remove {
        for rem in &plan.removals {
            if kept_paths.contains(&path_match_key(&rem.rel_out)) {
                continue;
            }
            if failed_sources.contains(&rem.source) {
                tracing::warn!(
                    "keeping {} because its replacement export did not succeed",
                    rem.rel_out
                );
                continue;
            }
            match std::fs::symlink_metadata(&rem.path) {
                Ok(meta) if meta.is_file() => {
                    // Before deleting, verify that the file on disk still matches
                    // our manifest record by size and BLAKE3 hash. If modified
                    // outside greycard, leave it on disk and stop tracking it.
                    let ours = manifest
                        .entries
                        .get(&rem.rel_out)
                        .is_some_and(|entry| output_matches(&rem.path, entry, true));
                    if !ours {
                        tracing::warn!(
                            "{} was modified outside greycard; left on disk",
                            rem.rel_out
                        );
                        manifest.entries.remove(&rem.rel_out);
                        left_on_disk += 1;
                    } else {
                        match std::fs::remove_file(&rem.path) {
                            Ok(()) => {
                                tracing::info!("removed {}", rem.path.display());
                                manifest.entries.remove(&rem.rel_out);
                                removed += 1;
                                prune_empty_parents(&plan.target.destination, &rem.path);
                            }
                            Err(e) => {
                                failed.push((rem.path.display().to_string(), e.to_string()));
                                continue;
                            }
                        }
                    }
                }
                Ok(_) => {
                    // Not a regular file (e.g. replaced by a folder or symlink):
                    // leave it alone and stop tracking it.
                    tracing::warn!("{} is no longer a regular file; left on disk", rem.rel_out);
                    manifest.entries.remove(&rem.rel_out);
                    left_on_disk += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // Already gone from disk; drop the stale manifest entry.
                    manifest.entries.remove(&rem.rel_out);
                    removed += 1;
                }
                Err(e) => {
                    // Stat error (permission denied, I/O error, etc.): fail and
                    // keep the entry in the manifest rather than forgetting it.
                    failed.push((rem.path.display().to_string(), e.to_string()));
                    continue;
                }
            }
            if let Some(mpath) = manifest_file
                && let Err(e) = manifest.save_to(mpath)
            {
                failed.push((mpath.display().to_string(), e.to_string()));
            }
        }
    }

    let line = summary_line(
        &target_name,
        false,
        added,
        updated,
        unchanged,
        removed,
        left_on_disk,
        &failed,
    );
    PublishOutcome {
        target: target_name,
        dry_run: false,
        added,
        updated,
        unchanged,
        removed,
        left_on_disk,
        left_out,
        no_version,
        canceled,
        failed,
        line,
    }
}

#[allow(clippy::too_many_arguments)]
fn summary_line(
    target: &str,
    dry_run: bool,
    added: usize,
    updated: usize,
    unchanged: usize,
    removed: usize,
    left_on_disk: usize,
    failed: &[(String, String)],
) -> String {
    let prefix = if dry_run {
        format!("publish {target} (dry run)")
    } else {
        format!("publish {target}")
    };
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(if dry_run {
            format!("{added} to add")
        } else {
            format!("{added} added")
        });
    }
    if updated > 0 {
        parts.push(if dry_run {
            format!("{updated} to update")
        } else {
            format!("{updated} updated")
        });
    }
    if removed > 0 {
        parts.push(if dry_run {
            format!("{removed} to remove")
        } else {
            format!("{removed} removed")
        });
    }
    if left_on_disk > 0 {
        parts.push(format!("{left_on_disk} left on disk"));
    }
    if unchanged > 0 {
        parts.push(format!("{unchanged} unchanged"));
    }
    if !failed.is_empty() {
        parts.push(format!("{} failed", failed.len()));
    }
    if parts.is_empty() {
        format!("{prefix}: nothing to publish")
    } else {
        format!("{prefix}: {}", parts.join(", "))
    }
}

/// Discover frames under `root`, optionally recursing into non-hidden
/// subfolders without following symlinks to folders. Any unreadable
/// subfolder or broken symlink returns an error immediately so nothing
/// is removed on a partial read.
fn discover_files(root: &Path, recursive: bool, jpegs_apart: bool) -> Result<Vec<PathBuf>> {
    if !recursive {
        check_broken_links(root)?;
        return greycard_library::files::list_files(root, jpegs_apart);
    }
    let mut dirs = vec![root.to_path_buf()];
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        out.extend(greycard_library::files::list_files(&dir, jpegs_apart)?);
        let mut subdirs = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                // A broken link (for example to an unmounted drive) is treated
                // as an unreachable part of the source.
                std::fs::metadata(entry.path()).with_context(|| {
                    format!(
                        "unreachable link in publish source: {}",
                        entry.path().display()
                    )
                })?;
                continue;
            }
            if !ft.is_dir() {
                continue;
            }
            subdirs.push(entry.path());
        }
        subdirs.sort();
        // Push in reverse so `pop()` visits subfolders in sorted order.
        for sub in subdirs.into_iter().rev() {
            dirs.push(sub);
        }
    }
    Ok(out)
}

fn check_broken_links(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if entry.file_type()?.is_symlink() {
            std::fs::metadata(entry.path()).with_context(|| {
                format!(
                    "unreachable link in publish source: {}",
                    entry.path().display()
                )
            })?;
        }
    }
    Ok(())
}

fn output_matches(path: &Path, entry: &PublishedEntry, verify: bool) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != entry.bytes {
        return false;
    }
    if verify {
        return !entry.hash.is_empty()
            && queue::hash_file(path)
                .is_ok_and(|(bytes, hash)| bytes == entry.bytes && hash == entry.hash);
    }
    if let (Some(expected), Some(actual)) = (entry.mtime, file_mtime(&meta)) {
        // Allow 2 s tolerance for FUSE/rclone/FAT timestamp rounding.
        actual.abs_diff(expected) <= 2
    } else {
        true
    }
}

fn file_mtime(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// Remove empty parent folders of `removed_file`, walking upward up to
/// (never including) `root`. Never touches unrelated empty folders.
fn prune_empty_parents(root: &Path, removed_file: &Path) {
    let mut cur = removed_file.parent();
    while let Some(dir) = cur {
        if dir == root || !dir.starts_with(root) {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

fn sidecar_filter(text: &str) -> Result<greycard_library::Filter> {
    let filter = greycard_library::Filter::parse(text)?;
    for (term, token) in filter
        .terms
        .iter()
        .zip(greycard_library::filter::tokens(text))
    {
        let missing = matches!(term, greycard_library::filter::Term::Missing(_));
        anyhow::ensure!(
            term.is_meta() && !missing,
            "--filter: {token} needs the library's index, which publish does not read; \
             publish filters on rating, flag, label, name, keyword, kind, and plain words"
        );
    }
    Ok(filter)
}

fn passes(
    filter: &greycard_library::Filter,
    path: &Path,
    meta: &greycard_edit::meta::Meta,
) -> bool {
    filter
        .terms
        .iter()
        .all(|t| t.on_meta(path, meta) == Some(true))
}

fn path_to_slash(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{remove_dir_retry, scratch_dir};

    fn write_tiny_dng(path: &Path, tint: [f32; 3]) {
        use greycard_core::raw::{
            Calibration, CfaPattern, LevelPattern, Levels, Orientation, RawFrame, Samples,
            SensorLayout,
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let width = 16;
        let height = 16;
        let m = greycard_core::color::WORKING_SPACE
            .from_xyz_matrix()
            .expect("working space matrix");
        let frame = RawFrame {
            make: "Test".into(),
            model: "Cam".into(),
            other_names: Vec::new(),
            width,
            height,
            channels: 1,
            layout: SensorLayout::Cfa(CfaPattern::rggb()),
            samples: Samples::U16(Vec::new()),
            levels: Levels {
                black: LevelPattern::uniform(0.0, 1),
                white: LevelPattern::uniform(65535.0, 1),
                black_deltas: None,
                saturation: None,
            },
            as_shot_coefficients: Some([2.0, 1.0, 1.6]),
            calibrations: vec![Calibration {
                illuminant: 21,
                color_matrix: m.rows.iter().flatten().map(|v| *v as f32).collect(),
                forward_matrix: None,
            }],
            crop: None,
            orientation: Orientation::Normal,
            shot: Default::default(),
            dng: Default::default(),
        };
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let ramp = 0.05 + 0.8 * x as f32 / width as f32;
                let wave = 0.5 + 0.1 * (y as f32 * 0.2).sin();
                data.extend_from_slice(&[
                    ramp * wave * tint[0],
                    ramp * wave * tint[1],
                    ramp * wave * tint[2],
                ]);
            }
        }
        let image = greycard_core::CameraImage::from_data(width, height, data).unwrap();
        let mut file = std::fs::File::create(path).unwrap();
        greycard_core::dng::write_linear_dng(
            &mut file,
            &frame,
            &image,
            [2.0, 1.0, 1.6],
            &Default::default(),
        )
        .unwrap();
    }

    #[test]
    fn store_add_list_remove_duplicate_nested_destination_and_lock() {
        let dir = scratch_dir("publish-store");
        let pdir = dir.join("publish");
        let cfg = store_path(&pdir);
        let src = dir.join("src");
        let dst = dir.join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let mut store = Store::load_from(&cfg).unwrap();
        assert!(store.targets.is_empty());

        let target = Target {
            name: "web".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: false,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: Some(1200),
            format: Some("jxl".into()),
            version_name: None,
        };
        assert_eq!(store.add(target.clone(), false).unwrap(), Replaced::Added);
        assert!(store.add(target.clone(), false).is_err());
        assert_eq!(
            store.add(target.clone(), true).unwrap(),
            Replaced::Replaced(Box::new(target.clone()))
        );

        // Two targets with the same or nested destination folder are refused.
        let mut dup_dst = target.clone();
        dup_dst.name = "other".into();
        assert!(store.add(dup_dst, false).is_err());

        let mut nested_dst = target.clone();
        nested_dst.name = "child".into();
        nested_dst.destination = dst.join("sub");
        assert!(store.add(nested_dst, false).is_err());

        store.save_to(&cfg).unwrap();
        let reloaded = Store::load_from(&cfg).unwrap();
        assert_eq!(reloaded.get("web"), Some(&target));

        // Same source and destination is refused.
        let mut bad = target.clone();
        bad.name = "bad".into();
        bad.destination = src.clone();
        assert!(store.add(bad, false).is_err());

        // Destination inside source is refused even when non-recursive.
        let mut nested = target.clone();
        nested.name = "nested".into();
        nested.recursive = false;
        nested.destination = src.join("exports");
        assert!(store.add(nested, false).is_err());

        // Symlink-then-parent (`ln/../out` resolving inside `src`) is also refused.
        #[cfg(unix)]
        {
            let sub = src.join("inner");
            std::fs::create_dir_all(&sub).unwrap();
            let link = dir.join("ln");
            std::os::unix::fs::symlink(&sub, &link).unwrap();
            let mut tricky = target.clone();
            tricky.name = "tricky".into();
            tricky.destination = link.join("..").join("out");
            assert!(store.add(tricky, false).is_err());
        }

        assert!(validate_name("../evil").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("   ").is_err());
        assert_eq!(parse_format("jxl").unwrap(), Format::JpegXl);

        // Concurrent run lock refuses a second holder until dropped.
        let lock1 = RunLock::acquire(&pdir, "web").unwrap();
        assert!(RunLock::acquire(&pdir, "web").is_err());
        drop(lock1);
        assert!(RunLock::acquire(&pdir, "web").is_ok());

        let mut store = reloaded;
        assert!(store.remove("web").is_some());
        assert!(store.get("web").is_none());

        remove_dir_retry(&dir);
    }

    /// Review #1 + Critical #2: when a foreign or externally modified file
    /// holds `a.png` so publish lands beside it as `a-1.png`, a second run
    /// recognizes `a-1.png` as unchanged and never removes it, and an edit
    /// updates `a-1.png` in place.
    #[test]
    fn beside_landing_is_not_removed_on_second_run() {
        let dir = scratch_dir("publish-beside");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        let target = Target {
            name: "beside".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        // Run 1: publishes `a.png` and `b.png`.
        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a.png").is_file());

        // Externally modify `a.png` and edit `a.dng` -> lands beside as `a-1.png`.
        std::fs::write(dst.join("a.png"), b"edited by another app").unwrap();
        let default_edit = greycard_edit::Edit::default();
        let mut sc = greycard_edit::Sidecar::load(&a, &default_edit)
            .unwrap()
            .unwrap_or_default();
        let mut edit = sc.current().clone();
        edit.light.exposure = 0.75;
        sc.record(edit);
        sc.save(&a).unwrap();

        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out2.succeeded(), "failed: {:?}", out2.failed);
        assert_eq!(
            std::fs::read(dst.join("a.png")).unwrap(),
            b"edited by another app"
        );
        assert!(dst.join("a-1.png").is_file());
        assert!(manifest.entries.contains_key("a-1.png"));
        assert!(!manifest.entries.contains_key("a.png"));

        // Run 3: `a-1.png` is unchanged and NOT scheduled for removal, even
        // when `b.dng` has an unreadable sidecar.
        std::fs::write(src.join("b.dng.gcd"), b"{bad").unwrap();
        let p3 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert!(p3.removals.is_empty(), "removals: {:?}", p3.removals);
        assert_eq!(p3.unchanged, vec!["a-1.png".to_string()]);
        let out3 = run(p3, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(!out3.succeeded());
        assert!(dst.join("a-1.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Critical #1: one unready frame must NOT cancel exports for other frames
    /// or let removals delete files whose replacement export did not run.
    #[test]
    fn one_unready_frame_does_not_cancel_other_exports_or_delete_old_files() {
        let dir = scratch_dir("publish-unready-no-cancel");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        let mut target = Target {
            name: "mixed".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a.png").is_file());
        assert!(dst.join("b.png").is_file());

        // Switch format PNG -> JPEG while `b`'s sidecar is unreadable:
        // `a.jpg` MUST still be exported and `b.png` MUST be kept.
        target.format = Some("jpeg".into());
        std::fs::write(src.join("b.dng.gcd"), b"{bad").unwrap();

        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p2.unready.len(), 1);
        assert_eq!(p2.to_export.len(), 1);
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(!out2.succeeded());
        assert!(dst.join("a.jpg").is_file());
        assert!(!dst.join("a.png").exists());
        assert!(dst.join("b.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Critical #3: filter matching nothing must stop and remove nothing even
    /// when another frame has an unreadable sidecar.
    #[test]
    fn filter_matching_nothing_stops_even_with_unready_frame() {
        let dir = scratch_dir("publish-filter-empty-unready");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);
        for path in [&a, &b] {
            let mut sc = greycard_edit::Sidecar::default();
            sc.meta.flag = greycard_edit::meta::Flag::Pick;
            sc.save(path).unwrap();
        }

        let target = Target {
            name: "filt".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);

        // Unpick `a` and corrupt `b`'s sidecar -> `plan` must error and keep `a.png`.
        let default_edit = greycard_edit::Edit::default();
        let mut sc_a = greycard_edit::Sidecar::load(&a, &default_edit)
            .unwrap()
            .unwrap();
        sc_a.meta.flag = greycard_edit::meta::Flag::None;
        sc_a.save(&a).unwrap();
        std::fs::write(src.join("b.dng.gcd"), b"{bad").unwrap();

        assert!(plan(&target, &manifest, &shared, &opts, None).is_err());
        assert!(dst.join("a.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Critical #4 (Review item 8): after switching a target to a named
    /// version, a failed export must keep the older main-version file.
    #[test]
    fn failed_version_replacement_keeps_old_file() {
        let dir = scratch_dir("publish-ver-fail");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        let mut target = Target {
            name: "ver".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a.png").is_file());

        let d = greycard_edit::Edit::default();
        for p in [&a, &b] {
            let mut sc = greycard_edit::Sidecar::load(p, &d)
                .unwrap()
                .unwrap_or_default();
            sc.new_version(None, Some("bw")).unwrap();
            sc.save(p).unwrap();
        }
        target.version_name = Some("bw".into());
        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        std::fs::write(&a, b"not a dng").unwrap();
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(!out2.succeeded());
        assert!(dst.join("a.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Important #4: a kept file belonging to frame `x/IMG.dng` must NOT be
    /// overwritten by another frame `y/IMG.dng` with the same output name.
    #[test]
    fn another_frame_cannot_overwrite_kept_file_of_different_source() {
        let dir = scratch_dir("publish-no-cross-overwrite");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let x = src.join("x").join("IMG.dng");
        let y = src.join("y").join("IMG.dng");
        write_tiny_dng(&x, [0.9, 0.2, 0.2]);
        write_tiny_dng(&y, [0.2, 0.2, 0.9]);

        let mut sc_x = greycard_edit::Sidecar::default();
        sc_x.meta.flag = greycard_edit::meta::Flag::Pick;
        sc_x.save(&x).unwrap();

        let target = Target {
            name: "flat".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: true,
            mirror_folders: false,
            remove: false,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        // Publish `x/IMG.dng` -> `dst/IMG.png`.
        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        let x_bytes = std::fs::read(dst.join("IMG.png")).unwrap();

        // Unpick `x` (with `remove: false`, so `IMG.png` is kept) and pick `y`.
        let d = greycard_edit::Edit::default();
        let mut sc_x = greycard_edit::Sidecar::load(&x, &d).unwrap().unwrap();
        sc_x.meta.flag = greycard_edit::meta::Flag::None;
        sc_x.save(&x).unwrap();
        let mut sc_y = greycard_edit::Sidecar::default();
        sc_y.meta.flag = greycard_edit::meta::Flag::Pick;
        sc_y.save(&y).unwrap();

        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out2.succeeded(), "failed: {:?}", out2.failed);
        // `x`'s kept `IMG.png` must remain untouched; `y` lands beside as `IMG-1.png`.
        assert_eq!(std::fs::read(dst.join("IMG.png")).unwrap(), x_bytes);
        assert!(dst.join("IMG-1.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Important #5 & #12: an unopenable library index fails closed, and a
    /// manifest save failure makes the run exit failed.
    #[test]
    fn corrupt_library_fails_closed_and_manifest_save_failure_fails_run() {
        let dir = scratch_dir("publish-fail-closed");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let target = Target {
            name: "strict".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: false,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        // Corrupt library.sqlite -> `plan` must fail closed.
        let bad_db = dir.join("library.sqlite");
        std::fs::write(&bad_db, b"not a sqlite db").unwrap();
        assert!(plan(&target, &manifest, &shared, &opts, Some(bad_db)).is_err());

        // Manifest path pointing at an existing directory -> save fails and
        // `run` reports failure (exit code 1).
        let bad_manifest_path = dir.join("manifest-is-a-dir");
        std::fs::create_dir_all(&bad_manifest_path).unwrap();
        let p = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out = run(
            p,
            &mut manifest,
            Some(&bad_manifest_path),
            &opts,
            Err("test".into()),
        );
        assert!(!out.succeeded());
        assert_eq!(out.code(), FAILED);

        remove_dir_retry(&dir);
    }

    /// Important #14: changing Name from `{name}-2` to `{name}` must NOT be
    /// mistaken for a `landed_beside` numbered copy.
    #[test]
    fn explicit_numbered_name_change_is_not_treated_as_landed_beside() {
        let dir = scratch_dir("publish-name-dash2");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let target = Target {
            name: "rename".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let mut shared = Shared::default();
        shared.export.name = "{name}-2".into();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a-2.png").is_file());
        assert!(!manifest.entries["a-2.png"].landed_beside);

        // Change export Name to `{name}` -> must schedule `a.png` + remove `a-2.png`.
        shared.export.name = "{name}".into();
        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p2.update_count(), 1);
        assert_eq!(p2.to_export[0].rel_out, "a.png");
        assert_eq!(p2.removals.len(), 1);
        assert_eq!(p2.removals[0].rel_out, "a-2.png");

        remove_dir_retry(&dir);
    }

    /// Review #2: an unreachable sidecar fails the frame and protects its
    /// published file from removal.
    #[test]
    fn unreachable_sidecar_protects_published_file() {
        let dir = scratch_dir("publish-unreachable-sc");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        for path in [&a, &b] {
            let mut sc = greycard_edit::Sidecar::default();
            sc.meta.flag = greycard_edit::meta::Flag::Pick;
            sc.save(path).unwrap();
        }

        let target = Target {
            name: "guarded".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a.png").is_file());

        // Replace `a.dng.gcd` with a folder so reading fails cross-platform.
        std::fs::remove_file(src.join("a.dng.gcd")).unwrap();
        std::fs::create_dir(src.join("a.dng.gcd")).unwrap();

        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p2.unready.len(), 1);
        assert!(p2.removals.is_empty());
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(!out2.succeeded());
        assert!(dst.join("a.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Review #3: `status` and `--dry-run` must never write `.gcd` files, even
    /// when a Lightroom `.xmp` with develop settings sits beside a frame.
    #[test]
    fn dry_run_does_not_write_gcd_from_lightroom_xmp() {
        let dir = scratch_dir("publish-dry-no-gcd");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
    xmp:Rating="4"
    crs:Exposure2012="+0.50"/>
</rdf:RDF>
</x:xmpmeta>"#;
        std::fs::write(src.join("a.xmp"), xmp).unwrap();

        let target = Target {
            name: "dryxmp".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: false,
            filter: Some("rating>=3".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let dry_opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };

        let p = plan(&target, &manifest, &shared, &dry_opts, None).unwrap();
        assert_eq!(p.add_count(), 1);
        assert!(!src.join("a.dng.gcd").exists());
        assert!(!src.join(".greycard").exists());

        remove_dir_retry(&dir);
    }

    /// Review #4: an empty subfolder that had published files or a broken
    /// symlink inside the source stops planning without removing anything.
    #[test]
    fn empty_subfolder_and_broken_symlink_stop_without_removing() {
        let dir = scratch_dir("publish-sub-away");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("keep").join("a.dng");
        let b = src.join("away").join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        let target = Target {
            name: "tree".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: true,
            mirror_folders: true,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("away").join("b.png").is_file());

        std::fs::remove_file(&b).unwrap();
        let err = plan(&target, &manifest, &shared, &opts, None);
        assert!(err.is_err());
        assert!(dst.join("away").join("b.png").is_file());

        #[cfg(unix)]
        {
            write_tiny_dng(&b, [0.3, 0.6, 0.9]);
            std::os::unix::fs::symlink(dir.join("unmounted-drive"), src.join("drive-link"))
                .unwrap();
            let err = plan(&target, &manifest, &shared, &opts, None);
            assert!(err.is_err());
            assert!(dst.join("away").join("b.png").is_file());
        }

        remove_dir_retry(&dir);
    }

    /// Review #5: if a format change causes the new export to fail, the
    /// previously published file for that frame is NOT removed.
    #[test]
    fn failed_export_keeps_previous_published_file() {
        let dir = scratch_dir("publish-failed-keeps-old");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let mut target = Target {
            name: "fmtchange".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert!(dst.join("a.png").is_file());

        target.format = Some("jpeg".into());
        std::fs::write(&a, b"not a valid dng").unwrap();
        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p2.removals.len(), 1);
        assert_eq!(p2.removals[0].rel_out, "a.png");

        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(!out2.succeeded());
        assert_eq!(out2.removed, 0);
        assert!(dst.join("a.png").is_file());
        assert!(manifest.entries.contains_key("a.png"));

        remove_dir_retry(&dir);
    }

    /// Review #6: only empty parent folders of files actually removed by
    /// publish are pruned; unrelated empty folders in the destination stay.
    #[test]
    fn only_empty_parents_of_removed_files_are_pruned() {
        let dir = scratch_dir("publish-prune-only-ours");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("2025").join("a.dng");
        let b = src.join("2026").join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);
        for path in [&a, &b] {
            let mut sc = greycard_edit::Sidecar::default();
            sc.meta.flag = greycard_edit::meta::Flag::Pick;
            sc.save(path).unwrap();
        }

        let target = Target {
            name: "prune".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: true,
            mirror_folders: true,
            remove: true,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);

        let user_empty = dst.join("user-empty-folder");
        std::fs::create_dir_all(&user_empty).unwrap();

        let default_edit = greycard_edit::Edit::default();
        let mut sc_b = greycard_edit::Sidecar::load(&b, &default_edit)
            .unwrap()
            .unwrap();
        sc_b.meta.flag = greycard_edit::meta::Flag::None;
        sc_b.save(&b).unwrap();

        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out2 = run(p2, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out2.succeeded());
        assert_eq!(out2.removed, 1);
        assert!(!dst.join("2026").exists());
        assert!(user_empty.is_dir());

        remove_dir_retry(&dir);
    }

    /// Review #7: when the manifest already lists published files and the
    /// destination folder is missing or empty (unmounted drive), stop with
    /// an error instead of re-exporting everything into an empty mount point.
    #[test]
    fn missing_or_empty_destination_stops_when_manifest_has_entries() {
        let dir = scratch_dir("publish-dest-away");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let target = Target {
            name: "destaway".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: false,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);

        std::fs::remove_file(dst.join("a.png")).unwrap();
        assert!(plan(&target, &manifest, &shared, &opts, None).is_err());

        std::fs::remove_dir(&dst).unwrap();
        assert!(plan(&target, &manifest, &shared, &opts, None).is_err());

        remove_dir_retry(&dir);
    }

    /// Review #8: `{folder}` uses the library's `roots.json`, and an
    /// unreadable `roots.json` stops planning instead of renaming everything.
    #[test]
    fn folder_token_uses_library_roots_and_fails_on_unreadable_roots() {
        let dir = scratch_dir("publish-folder-roots");
        let pdir = dir.join("publish");
        let root = dir.join("photos");
        let src = root.join("2026").join("trip");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let db_path = dir.join("library.sqlite");
        let roots_path = greycard_library::Roots::path_beside(&db_path);
        let mut roots = greycard_library::Roots::default();
        roots.add(&root).unwrap();
        roots.save(&roots_path).unwrap();

        let mut shared = Shared::default();
        shared.export.name = "{folder}/{name}".into();

        let target = Target {
            name: "roots".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: false,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let mpath = manifest_path(&pdir, &target.name);
        let manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            dry_run: true,
            no_sidecars: true,
            ..Default::default()
        };

        let p = plan(&target, &manifest, &shared, &opts, Some(db_path.clone())).unwrap();
        assert_eq!(p.to_export.len(), 1);
        assert_eq!(p.to_export[0].rel_out, "2026/trip/a.png");

        std::fs::write(&roots_path, b"not valid json").unwrap();
        assert!(plan(&target, &manifest, &shared, &opts, Some(db_path)).is_err());

        remove_dir_retry(&dir);
    }

    #[test]
    fn publish_sync_add_unchanged_update_and_opt_in_remove() {
        let dir = scratch_dir("publish-sync");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("2026").join("a.dng");
        let b = src.join("2026").join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        for path in [&a, &b] {
            let mut sc = greycard_edit::Sidecar::default();
            sc.meta.flag = greycard_edit::meta::Flag::Pick;
            sc.save(path).unwrap();
        }

        let mut target = Target {
            name: "gallery".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: true,
            mirror_folders: true,
            remove: false,
            filter: Some("flag:pick".into()),
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions::default();

        let bad_opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };
        assert!(plan(&target, &manifest, &shared, &bad_opts, None).is_err());

        let dry_opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let p_dry = plan(&target, &manifest, &shared, &dry_opts, None).unwrap();
        let out_dry = run(p_dry, &mut manifest, None, &dry_opts, Err("test".into()));
        assert!(out_dry.line.contains("2 to add"), "line: {}", out_dry.line);

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p1.add_count(), 2);
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert_eq!(out1.added, 2);
        assert!(mpath.is_file());
        assert!(dst.join("2026").join("a.png").is_file());
        assert!(dst.join("2026").join("b.png").is_file());

        let unrelated = dst.join("README.txt");
        std::fs::write(&unrelated, b"keep me").unwrap();

        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert!(p2.is_up_to_date());
        assert_eq!(p2.unchanged.len(), 2);

        let default_edit = greycard_edit::Edit::default();
        let mut sc_a = greycard_edit::Sidecar::load(&a, &default_edit)
            .unwrap()
            .unwrap();
        let mut edit_a = sc_a.current().clone();
        edit_a.light.exposure = 1.0;
        sc_a.record(edit_a);
        sc_a.save(&a).unwrap();

        let mut sc_b = greycard_edit::Sidecar::load(&b, &default_edit)
            .unwrap()
            .unwrap();
        sc_b.meta.flag = greycard_edit::meta::Flag::None;
        sc_b.save(&b).unwrap();

        let p3 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p3.update_count(), 1);
        assert_eq!(p3.removals.len(), 0);
        assert_eq!(p3.stale_kept.len(), 1);
        assert_eq!(p3.stale_reason, Some(StaleReason::RemoveOff));

        let out3 = run(p3, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out3.succeeded(), "failed: {:?}", out3.failed);
        assert_eq!(out3.updated, 1);
        assert_eq!(out3.removed, 0);
        assert!(dst.join("2026").join("b.png").is_file());

        target.remove = true;
        let no_rem_opts = RunOptions {
            no_remove: true,
            ..Default::default()
        };
        let p4_skip = plan(&target, &manifest, &shared, &no_rem_opts, None).unwrap();
        assert_eq!(p4_skip.stale_reason, Some(StaleReason::NoRemoveFlag));

        let p4 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p4.removals.len(), 1);
        assert_eq!(p4.removals[0].rel_out, "2026/b.png");
        let out4 = run(p4, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out4.succeeded());
        assert_eq!(out4.removed, 1);
        assert!(!dst.join("2026").join("b.png").exists());
        assert!(unrelated.is_file());

        let mut sc_a = greycard_edit::Sidecar::load(&a, &default_edit)
            .unwrap()
            .unwrap();
        sc_a.meta.flag = greycard_edit::meta::Flag::None;
        sc_a.save(&a).unwrap();

        let err = plan(&target, &manifest, &shared, &opts, None);
        assert!(err.is_err());
        assert!(dst.join("2026").join("a.png").is_file());
        assert!(unrelated.is_file());

        remove_dir_retry(&dir);
    }

    #[test]
    fn removal_guards_protect_empty_source_unreadable_sidecar_and_modified_output() {
        let dir = scratch_dir("publish-guards");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        let b = src.join("b.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);
        write_tiny_dng(&b, [0.3, 0.6, 0.9]);

        let target = Target {
            name: "safe".into(),
            source: src.clone(),
            destination: dst.clone(),
            recursive: false,
            mirror_folders: false,
            remove: true,
            filter: None,
            export_preset: None,
            long_edge: None,
            format: Some("png".into()),
            version_name: None,
        };
        let shared = Shared::default();
        let mpath = manifest_path(&pdir, &target.name);
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert_eq!(out1.added, 2);

        let sc_opts = RunOptions::default();
        std::fs::write(src.join("a.dng.gcd"), b"{not valid json").unwrap();
        let p2 = plan(&target, &manifest, &shared, &sc_opts, None).unwrap();
        assert_eq!(p2.unready.len(), 1);
        assert!(p2.removals.is_empty());
        let out2 = run(
            p2,
            &mut manifest,
            Some(&mpath),
            &sc_opts,
            Err("test".into()),
        );
        assert!(!out2.succeeded());
        assert!(dst.join("a.png").is_file());
        std::fs::remove_file(src.join("a.dng.gcd")).unwrap();

        std::fs::write(dst.join("b.png"), b"edited by another app").unwrap();
        std::fs::remove_file(&b).unwrap();
        let p3 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p3.removals.len(), 1);
        let out3 = run(p3, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out3.succeeded());
        assert_eq!(out3.removed, 0);
        assert_eq!(out3.left_on_disk, 1);
        assert!(
            out3.line.contains("1 left on disk"),
            "summary line: {}",
            out3.line
        );
        assert!(dst.join("b.png").is_file());

        std::fs::remove_file(&a).unwrap();
        let err = plan(&target, &manifest, &shared, &opts, None);
        assert!(err.is_err());
        assert!(dst.join("a.png").is_file());

        remove_dir_retry(&dir);
    }

    /// Review #9: an outcome with unfinished/failed frames always reports
    /// `FAILED` (exit code 1), never `WRITTEN` (0).
    #[test]
    fn outcome_with_failed_or_canceled_frames_exits_failed() {
        let out = PublishOutcome {
            target: "t".into(),
            failed: vec![(
                "a.dng".into(),
                "export stopped before this frame finished".into(),
            )],
            ..Default::default()
        };
        assert!(!out.succeeded());
        assert_eq!(out.code(), FAILED);

        let canceled = PublishOutcome {
            target: "t".into(),
            canceled: 1,
            ..Default::default()
        };
        assert!(!canceled.succeeded());
        assert_eq!(canceled.code(), FAILED);
    }
}
