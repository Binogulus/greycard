//! Local-filesystem publish targets: keep an exported folder in sync
//! with a source folder of frames edited in greycard.
//!
//! A [`Target`] pairs a source folder (optionally walked recursively
//! and filtered by sidecar metadata) with a local destination folder
//! and export settings. Each target keeps a [`Manifest`] under
//! greycard's data directory (beside `collections/`) recording every
//! file it published — its source, export fingerprint
//! ([`crate::fingerprint::of`]), byte length, BLAKE3 content hash, and
//! mtime — saved atomically after each exported frame so `Ctrl+C`
//! loses no progress.
//!
//! Overwrites follow §1024 (`OnExists::OverwriteIfChanged` with
//! `Frame::ours` / `ours_beside` populated from both the sidecar and
//! the publish manifest): a file in the destination is replaced in
//! place only when its size and hash prove this target wrote it.
//! Removals are opt-in per target (`Target::remove`), and refuse to
//! delete anything if the source folder (or any subfolder of it) is
//! missing, unreadable, or suddenly empty (as with an unmounted drive),
//! if a filter matches nothing, if a frame's sidecar cannot be read, or
//! if the published file was modified externally.

use std::collections::{BTreeMap, BTreeSet, HashSet};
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

/// Subdirectory under greycard's data folder (`<data_dir>/greycard/publish/`).
pub const DIR: &str = "publish";

/// A configured local-filesystem publish target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Unique human-friendly name (e.g. `web`, `portfolio`).
    pub name: String,
    /// Source folder containing RAWs and/or pictures.
    pub source: PathBuf,
    /// Destination folder where exported files are kept in sync.
    pub destination: PathBuf,
    /// Walk subfolders of `source` recursively (skipping hidden folders
    /// and symlinks to directories).
    #[serde(default)]
    pub recursive: bool,
    /// Preserve subfolder structure under `destination` when `recursive`
    /// is enabled.
    #[serde(default)]
    pub mirror_folders: bool,
    /// Remove previously published files when their source disappears or
    /// no longer matches `filter`. Opt-in (false by default).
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

/// Default publish directory: `publish/` inside greycard's data folder,
/// beside `collections/`.
pub fn default_publish_dir() -> Option<PathBuf> {
    greycard_library::Library::data_dir().map(|d| d.join(DIR))
}

/// Path to `targets.json` inside `publish_dir`.
pub fn store_path(publish_dir: &Path) -> PathBuf {
    publish_dir.join("targets.json")
}

/// Path of a target's manifest file inside `publish_dir/manifests/`.
pub fn manifest_path(publish_dir: &Path, target_name: &str) -> PathBuf {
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
    publish_dir
        .join("manifests")
        .join(format!("{slug}-{short}.json"))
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

fn normalize_for_compare(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut clean = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }
    // Canonicalize the longest existing ancestor with `dunce::canonicalize`
    // so Windows `\\?\` verbatim prefixes and macOS `/var` symlinks never
    // disagree between an existing `source` and a not-yet-created `destination`.
    let mut tail = Vec::new();
    let mut cur = clean.as_path();
    let resolved = loop {
        if let Ok(canon) = dunce::canonicalize(cur) {
            let mut out = canon;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            break out;
        }
        let Some(name) = cur.file_name() else {
            break clean;
        };
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break clean;
        };
        cur = parent;
    };
    #[cfg(windows)]
    {
        PathBuf::from(resolved.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        resolved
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
    /// of the same name is rejected.
    pub fn add(&mut self, target: Target, force: bool) -> Result<Replaced> {
        validate_name(&target.name)?;
        validate_paths(&target.source, &target.destination)?;
        if let Some(fmt) = target.format.as_deref() {
            parse_format(fmt)?;
        }
        if let Some(filter) = target.filter.as_deref() {
            sidecar_filter(filter)?;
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
    /// Compute and report the sync plan without exporting or deleting files.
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
    /// Resolved path on disk.
    pub path: PathBuf,
    /// Whether the file still exists on disk right now.
    pub exists_on_disk: bool,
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
    /// Stale manifest entries left untouched because `target.remove` is false.
    pub stale_kept: Vec<PlannedRemoval>,
    /// Frames that could not be planned (unreadable sidecar or masks
    /// waiting on an unreachable raw shape). Each fails the run, and its
    /// published file is never removed.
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
/// the destination folder or manifest.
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

    struct Candidate {
        frame: queue::Frame,
        sidecar: greycard_edit::Sidecar,
        rel_source: String,
        rel_dir: PathBuf,
    }

    let mut candidates = Vec::new();
    let mut unready = Vec::new();
    let mut protected_sources: HashSet<String> = HashSet::new();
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

        let held = greycard_library::held::from_disk(
            &source,
            use_sidecars.then_some(placement),
            &fresh,
            greycard_edit_io::on_disk::frame_shape,
            greycard_edit_io::on_disk::Lift::Read,
        );
        if let Some(greycard_edit_io::on_disk::Trouble::Unreadable(e)) = held.trouble {
            // An unreadable sidecar is never treated as a frame that stopped
            // matching: fail the frame and protect any published output for it.
            let why = format!(
                "{}: sidecar could not be read: {e}",
                greycard_edit_io::on_disk::file_name(&source)
            );
            tracing::error!("{why}");
            unready.push((source.display().to_string(), why));
            protected_sources.insert(rel_source);
            continue;
        }
        let mut sidecar = held.sidecar;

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

    // If a filter or version name left out every frame in the source,
    // stop with an error (as `greycard export` does) and remove nothing.
    let left = filtered.len() + no_version.len();
    if candidates.is_empty() && unready.is_empty() && left > 0 {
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

    // Compute stems using the sheet's naming template.
    let shots = export_name::wants_shot(&sheet.name);
    let titles = export_name::wants_title(&sheet.name);
    let roots = export_name::wants_folder(&sheet.name).then(|| {
        index
            .as_deref()
            .and_then(|p| {
                greycard_library::Roots::load(&greycard_library::Roots::path_beside(p)).ok()
            })
            .unwrap_or_default()
    });
    let mut folders: std::collections::HashMap<&Path, String> = std::collections::HashMap::new();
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
    let mut desired_keys: BTreeSet<String> = BTreeSet::new();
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
        let lower = rel_out.to_ascii_lowercase();
        if let Some(prev_src) = seen_lower.insert(lower, cand.rel_source.clone()) {
            anyhow::bail!(
                "two frames map to the same published file {rel_out:?}: {prev_src} and {} \
                 (enable --recursive without --flat, or adjust the export naming template)",
                cand.rel_source
            );
        }
        cand.frame.out = target.destination.join(&rel_out_path);
        desired_keys.insert(rel_out.clone());
        resolved.push((cand, rel_out));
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
        let entry = manifest.entries.get(&rel_out);
        if let Some(entry) = entry
            && !entry.fingerprint.is_empty()
            && entry.fingerprint == fp
            && output_matches(&cand.frame.out, entry, opts.verify)
        {
            unchanged.push(rel_out);
            continue;
        }

        // Populate §1024 ownership claims from both the sidecar and this
        // target's manifest so `OverwriteIfChanged` replaces only files
        // proved ours (by size and BLAKE3 hash) and lands beside if an
        // unrelated or externally modified file sits at `out`.
        let version_id = cand.frame.version.as_ref().map(|v| v.id.as_str());
        let (mut ours, ours_beside) = queue::claims(
            &cand.sidecar,
            version_id,
            &cand.frame.out,
            cand.frame.moved_from.as_deref(),
            OnExists::OverwriteIfChanged,
        );
        if let Some(entry) = entry {
            merge_manifest_claim(&mut ours, &cand.frame.out, entry);
        }
        cand.frame.ours = ours;
        cand.frame.ours_beside = ours_beside;

        let action = if entry.is_some() {
            FrameAction::Update
        } else {
            FrameAction::Add
        };
        to_export.push(PlannedFrame {
            action,
            rel_out,
            rel_source: cand.rel_source,
            fingerprint: fp,
            frame: cand.frame,
        });
    }

    let mut removals = Vec::new();
    let mut stale_kept = Vec::new();
    let do_remove = target.remove && !opts.no_remove;
    for (rel_out, entry) in &manifest.entries {
        if desired_keys.contains(rel_out) || protected_sources.contains(&entry.source) {
            continue;
        }
        let path = target.destination.join(Path::new(rel_out));
        let exists_on_disk = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
        let item = PlannedRemoval {
            rel_out: rel_out.clone(),
            path,
            exists_on_disk,
        };
        if do_remove {
            removals.push(item);
        } else {
            stale_kept.push(item);
        }
    }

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
        unready,
        no_version,
        filtered,
    })
}

/// Merge this target's manifest record into `ours` when the file on disk
/// has the expected byte length, so §1024's worker can verify its hash and
/// replace it in place even when `--no-sidecars` was used.
fn merge_manifest_claim(ours: &mut Option<queue::Ours>, out: &Path, entry: &PublishedEntry) {
    if entry.hash.is_empty() {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(out) else {
        return;
    };
    if !meta.is_file() || meta.len() != entry.bytes {
        return;
    }
    let written = queue::Written {
        hash: entry.hash.clone(),
        fingerprint: (!entry.fingerprint.is_empty()).then(|| entry.fingerprint.clone()),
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

    if !plan.to_export.is_empty() {
        if let Err(e) = std::fs::create_dir_all(&plan.target.destination) {
            failed.push((plan.target.destination.display().to_string(), e.to_string()));
            let line = summary_line(
                &target_name,
                false,
                added,
                updated,
                unchanged,
                removed,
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

        // Ensure all destination subdirectories exist before dispatching to the worker.
        for pf in &plan.to_export {
            if let Some(parent) = pf.frame.out.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                failed.push((parent.display().to_string(), e.to_string()));
            }
        }
    }

    if !plan.to_export.is_empty() && failed.is_empty() {
        tracing::info!("{}", lent_line(&lent));
        let total = plan.to_export.len();
        let meta: Vec<(FrameAction, String, String)> = plan
            .to_export
            .iter()
            .map(|pf| (pf.action, pf.rel_out.clone(), pf.rel_source.clone()))
            .collect();
        let frames: Vec<queue::Frame> = plan.to_export.into_iter().map(|pf| pf.frame).collect();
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
                } => match done {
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
                        let (action, planned_rel_out, rel_source) = &meta[index];
                        let actual_rel_out = path
                            .strip_prefix(&plan.target.destination)
                            .map(path_to_slash)
                            .unwrap_or_else(|_| planned_rel_out.clone());
                        match action {
                            FrameAction::Add => added += 1,
                            FrameAction::Update => updated += 1,
                        }
                        let ts = now_secs();
                        let (bytes, hash) = match (proof.bytes, proof.hash.clone()) {
                            (Some(b), Some(h)) => (b, h),
                            _ => queue::hash_file(&path).unwrap_or_else(|_| (0, String::new())),
                        };
                        let mtime = std::fs::metadata(&path).ok().and_then(|m| file_mtime(&m));
                        manifest.entries.insert(
                            actual_rel_out,
                            PublishedEntry {
                                source: rel_source.clone(),
                                version: version.clone(),
                                fingerprint: proof.fingerprint.clone().unwrap_or_default(),
                                bytes,
                                hash,
                                mtime,
                                published_at: ts,
                            },
                        );
                        if let Some(mpath) = manifest_file
                            && let Err(e) = manifest.save_to(mpath)
                        {
                            tracing::warn!("publish manifest not saved: {e}");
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
                                greycard_library::sync_note::note_disk_save(index, roots, &source);
                            }
                        }
                    }
                    queue::Done::Skipped { .. } => {}
                    queue::Done::Failed { message } => {
                        failed.push((source.display().to_string(), message));
                    }
                    queue::Done::Canceled => {
                        canceled += 1;
                    }
                },
                Outcome::SetDone { .. } => break,
                _ => {}
            }
        }
        worker.stop();
    }

    if plan.target.remove && !opts.no_remove {
        for rem in &plan.removals {
            let is_file = std::fs::symlink_metadata(&rem.path).is_ok_and(|m| m.is_file());
            if is_file {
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
                        }
                        Err(e) => {
                            failed.push((rem.path.display().to_string(), e.to_string()));
                        }
                    }
                }
            } else {
                // Already gone from disk; drop the stale manifest entry.
                manifest.entries.remove(&rem.rel_out);
                removed += 1;
            }
            if let Some(mpath) = manifest_file
                && let Err(e) = manifest.save_to(mpath)
            {
                tracing::warn!("publish manifest not saved: {e}");
            }
        }
        if plan.target.mirror_folders && plan.target.destination.is_dir() {
            prune_empty_dirs(&plan.target.destination, &plan.target.destination);
        }
    }

    let line = summary_line(
        &target_name,
        false,
        added,
        updated,
        unchanged,
        removed,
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

fn summary_line(
    target: &str,
    dry_run: bool,
    added: usize,
    updated: usize,
    unchanged: usize,
    removed: usize,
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
/// subdirectories without following directory symlinks. Any unreadable
/// subfolder returns an error immediately so nothing is removed on a
/// partial read.
fn discover_files(root: &Path, recursive: bool, jpegs_apart: bool) -> Result<Vec<PathBuf>> {
    if !recursive {
        return greycard_library::files::list_files(root, jpegs_apart);
    }
    let mut dirs = vec![root.to_path_buf()];
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        out.extend(greycard_library::files::list_files(&dir, jpegs_apart)?);
        let mut subdirs = Vec::new();
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            subdirs.push(entry.path());
        }
        subdirs.sort();
        // Push in reverse so `pop()` visits subdirectories in sorted order.
        for sub in subdirs.into_iter().rev() {
            dirs.push(sub);
        }
    }
    Ok(out)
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

fn prune_empty_dirs(root: &Path, dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            prune_empty_dirs(root, &entry.path());
        }
    }
    if dir != root {
        let _ = std::fs::remove_dir(dir);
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
    std::fs::write(&tmp, bytes)?;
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
    fn store_add_list_remove_and_validation() {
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

        assert!(validate_name("../evil").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name("   ").is_err());
        assert_eq!(parse_format("jxl").unwrap(), Format::JpegXl);

        let mut store = reloaded;
        assert!(store.remove("web").is_some());
        assert!(store.get("web").is_none());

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

        // `--no-sidecars` on a target with a filter is refused.
        let bad_opts = RunOptions {
            no_sidecars: true,
            ..Default::default()
        };
        assert!(plan(&target, &manifest, &shared, &bad_opts, None).is_err());

        // Dry run summary uses "to add" wording.
        let dry_opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let p_dry = plan(&target, &manifest, &shared, &dry_opts, None).unwrap();
        let out_dry = run(p_dry, &mut manifest, None, &dry_opts, Err("test".into()));
        assert!(out_dry.line.contains("2 to add"), "line: {}", out_dry.line);

        // 1. Initial publish adds both frames and persists manifest per frame.
        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p1.add_count(), 2);
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert_eq!(out1.added, 2);
        assert!(mpath.is_file());
        assert!(dst.join("2026").join("a.png").is_file());
        assert!(dst.join("2026").join("b.png").is_file());

        // Unrelated user file in destination must never be touched.
        let unrelated = dst.join("README.txt");
        std::fs::write(&unrelated, b"keep me").unwrap();

        // 2. Second run with no changes is a complete no-op.
        let mut manifest = Manifest::load_from(&mpath, &target.name).unwrap();
        let p2 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert!(p2.is_up_to_date());
        assert_eq!(p2.unchanged.len(), 2);

        // 3. Edit `a`'s exposure and unpick `b` while `remove` is still false:
        //    `a` updates, `b` is kept as stale rather than removed.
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

        let out3 = run(p3, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out3.succeeded(), "failed: {:?}", out3.failed);
        assert_eq!(out3.updated, 1);
        assert_eq!(out3.removed, 0);
        assert!(dst.join("2026").join("b.png").is_file());

        // 4. Enable `remove: true` -> now `2026/b.png` is removed.
        target.remove = true;
        let p4 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p4.removals.len(), 1);
        assert_eq!(p4.removals[0].rel_out, "2026/b.png");
        let out4 = run(p4, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out4.succeeded());
        assert_eq!(out4.removed, 1);
        assert!(!dst.join("2026").join("b.png").exists());
        assert!(unrelated.is_file());

        // 5. Unpick `a` too -> filter matches nothing, so `plan` stops with
        //    an error and `2026/a.png` is NOT removed.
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

        // Initial publish of both frames.
        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert_eq!(out1.added, 2);

        // Guard 1: corrupt `a.dng.gcd` (with sidecars enabled) -> `a` fails,
        // `a.png` is NOT removed.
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

        // Guard 2: modify `b.png` externally and delete `b.dng` -> `b.png` is
        // left on disk rather than deleted.
        std::fs::write(dst.join("b.png"), b"edited by another app").unwrap();
        std::fs::remove_file(&b).unwrap();
        let p3 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        assert_eq!(p3.removals.len(), 1);
        let out3 = run(p3, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out3.succeeded());
        assert_eq!(out3.removed, 0);
        assert_eq!(out3.left_on_disk, 1);
        assert!(dst.join("b.png").is_file());

        // Guard 3: remove the last source file `a.dng` so `src` is suddenly
        // empty -> `plan` refuses with an error and `a.png` stays untouched.
        std::fs::remove_file(&a).unwrap();
        let err = plan(&target, &manifest, &shared, &opts, None);
        assert!(err.is_err());
        assert!(dst.join("a.png").is_file());

        remove_dir_retry(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_subfolder_stops_plan_without_removing_anything() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("publish-unreadable-sub");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let sub = src.join("sub");
        let a = src.join("a.dng");
        let b = sub.join("b.dng");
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
        assert!(dst.join("sub").join("b.png").is_file());

        // Make `sub` unreadable -> `plan` must error and leave `sub/b.png` intact.
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
        let res = plan(&target, &manifest, &shared, &opts, None);
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o755)).unwrap();

        // When running as root (e.g., some CI containers), chmod 000 is still readable.
        if res.is_err() {
            assert!(dst.join("sub").join("b.png").is_file());
        }

        remove_dir_retry(&dir);
    }

    #[test]
    fn externally_modified_destination_is_not_overwritten_in_place() {
        let dir = scratch_dir("publish-no-clobber");
        let pdir = dir.join("publish");
        let src = dir.join("src");
        let dst = dir.join("dst");
        let a = src.join("a.dng");
        write_tiny_dng(&a, [0.8, 0.5, 0.3]);

        let target = Target {
            name: "noclub".into(),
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

        // Pre-existing unrelated file at `dst/a.png` must not be clobbered.
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("a.png"), b"foreign image").unwrap();

        let p1 = plan(&target, &manifest, &shared, &opts, None).unwrap();
        let out1 = run(p1, &mut manifest, Some(&mpath), &opts, Err("test".into()));
        assert!(out1.succeeded(), "failed: {:?}", out1.failed);
        assert_eq!(std::fs::read(dst.join("a.png")).unwrap(), b"foreign image");
        assert!(dst.join("a-1.png").is_file());

        remove_dir_retry(&dir);
    }
}
