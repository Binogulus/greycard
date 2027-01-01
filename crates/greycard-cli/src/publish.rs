//! `greycard publish`: keep local exported folders synchronized with
//! source folders of frames edited in greycard.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Subcommand;
use greycard_engine::headless::{FAILED, LEFT_OUT, WRITTEN};
use greycard_engine::publish::{
    self, FrameAction, Manifest, PublishPlan, Replaced, RunOptions, Store, Target,
};
use greycard_engine::settings::Shared;

#[derive(Subcommand)]
pub(crate) enum PublishAction {
    /// Register a new local-filesystem publish target
    Add {
        /// Unique name for this publish target (e.g. `web`, `portfolio`)
        name: String,
        /// Source folder containing RAWs and/or pictures
        source: PathBuf,
        /// Local destination folder kept in sync with the source
        destination: PathBuf,
        /// Scan subfolders of the source recursively (skipping hidden
        /// folders and symlinks to directories)
        #[arg(short, long)]
        recursive: bool,
        /// With --recursive, flatten outputs into the destination root
        /// instead of mirroring the source's subfolder tree
        #[arg(long, requires = "recursive")]
        flat: bool,
        /// Remove previously published files when their source disappears
        /// or no longer matches --filter (off by default)
        #[arg(long)]
        remove: bool,
        /// Only publish frames matching this sidecar filter (e.g.
        /// 'flag:pick rating>=3')
        #[arg(long, value_name = "TERMS")]
        filter: Option<String>,
        /// Export preset name from greycard's settings
        #[arg(long, value_name = "NAME")]
        export_preset: Option<String>,
        /// Maximum long edge in pixels (never enlarges)
        #[arg(long, value_name = "PX")]
        long_edge: Option<u32>,
        /// Output format override: jpeg, png, tiff, tiff8, webp, or jxl
        #[arg(long, value_name = "FMT")]
        format: Option<String>,
        /// Export this named version of each frame rather than its main edit
        #[arg(long, value_name = "NAME")]
        version_name: Option<String>,
        /// Replace an existing publish target of the same name. Keeps the
        /// existing manifest when the destination folder is unchanged so
        /// already-published files stay tracked; clears the manifest when
        /// the destination changes (leaving files in the old folder
        /// untouched on disk)
        #[arg(long)]
        force: bool,
    },
    /// List all configured publish targets
    List,
    /// Remove a configured publish target (leaves exported files on disk)
    Remove {
        /// Name of the publish target to remove
        name: String,
    },
    /// Show pending additions, updates, and removals without writing anything
    Status {
        /// Name of one target to inspect; omit to inspect all targets
        name: Option<String>,
        /// Verify existing destination files by hashing their bytes
        /// (slower on FUSE/network mounts like rclone)
        #[arg(long)]
        verify: bool,
    },
    /// Synchronize one publish target (or all of them with --all)
    Run {
        /// Name of the publish target to synchronize
        #[arg(conflicts_with = "all")]
        name: Option<String>,
        /// Synchronize every configured publish target
        #[arg(long)]
        all: bool,
        /// Print what would be added, updated, or removed without touching disk
        #[arg(long)]
        dry_run: bool,
        /// Keep previously published files even if --remove is enabled on
        /// this target
        #[arg(long)]
        no_remove: bool,
        /// Verify existing destination files by hashing their bytes
        /// (slower on FUSE/network mounts like rclone)
        #[arg(long)]
        verify: bool,
        /// Neither read nor write sidecars (refused on targets with a
        /// filter or version name)
        #[arg(long)]
        no_sidecars: bool,
        /// Write sidecars under `.greycard/` over the editor's setting
        #[arg(long)]
        sidecar_folder: bool,
        /// Write an `.xmp` with each sidecar over the editor's setting
        #[arg(long)]
        xmp_sidecars: bool,
        /// Develop on the CPU alone, without the GPU
        #[arg(long)]
        cpu: bool,
    },
}

pub(crate) fn run(dir: Option<PathBuf>, action: PublishAction) -> Result<u8> {
    let publish_dir = match dir {
        Some(p) => p,
        None => publish::default_publish_dir()
            .context("could not determine data directory for publish")?,
    };
    let store_path = publish::store_path(&publish_dir);
    let shared = Shared::load();

    match action {
        PublishAction::Add {
            name,
            source,
            destination,
            recursive,
            flat,
            remove,
            filter,
            export_preset,
            long_edge,
            format,
            version_name,
            force,
        } => {
            let name = publish::validate_name(&name)?;
            let format = match format {
                Some(f) => Some(publish::format_key(publish::parse_format(&f)?).to_string()),
                None => None,
            };
            let source = absolutize(source)?;
            let destination = absolutize(destination)?;
            let target = Target {
                name: name.clone(),
                source,
                destination,
                recursive,
                mirror_folders: recursive && !flat,
                remove,
                filter,
                export_preset,
                long_edge,
                format,
                version_name,
            };
            let mut store = Store::load_from(&store_path)?;
            let replaced = store.add(target.clone(), force)?;
            store.save_to(&store_path)?;
            let mpath = publish::manifest_path(&publish_dir, &target.name);
            println!(
                "saved publish target {:?}: {} -> {} (remove: {})",
                target.name,
                target.source.display(),
                target.destination.display(),
                if target.remove { "on" } else { "off" }
            );
            if let Replaced::Replaced(prev) = replaced {
                if prev.destination != target.destination {
                    if mpath.exists() {
                        let _ = std::fs::remove_file(&mpath);
                    }
                    println!(
                        "  destination changed: cleared previous manifest (files in {} were left untouched)",
                        prev.destination.display()
                    );
                } else if mpath.exists() {
                    println!(
                        "  kept existing manifest (files already published in {} stay tracked)",
                        target.destination.display()
                    );
                }
            }
            Ok(WRITTEN)
        }
        PublishAction::List => {
            let store = Store::load_from(&store_path)?;
            if store.targets.is_empty() {
                println!("no publish targets configured");
                return Ok(WRITTEN);
            }
            for target in &store.targets {
                let mpath = publish::manifest_path(&publish_dir, &target.name);
                let tracked = Manifest::load_from(&mpath, &target.name)
                    .map(|m| m.entries.len())
                    .unwrap_or(0);
                println!("{}", target.name);
                println!("  source:      {}", target.source.display());
                println!("  destination: {}", target.destination.display());
                if target.recursive {
                    let layout = if target.mirror_folders {
                        "mirror"
                    } else {
                        "flat"
                    };
                    println!("  recursive:   yes ({layout})");
                }
                println!(
                    "  remove:      {}",
                    if target.remove { "yes" } else { "no" }
                );
                if let Some(f) = &target.filter {
                    println!("  filter:      {f}");
                }
                if let Some(p) = &target.export_preset {
                    println!("  preset:      {p}");
                }
                if let Some(fmt) = &target.format {
                    println!("  format:      {fmt}");
                }
                if let Some(px) = target.long_edge {
                    println!("  long edge:   {px} px");
                }
                if let Some(v) = &target.version_name {
                    println!("  version:     {v}");
                }
                println!("  published:   {tracked} files");
            }
            Ok(WRITTEN)
        }
        PublishAction::Remove { name } => {
            let mut store = Store::load_from(&store_path)?;
            let Some(removed) = store.remove(&name) else {
                anyhow::bail!("no publish target named {name:?}");
            };
            store.save_to(&store_path)?;
            let mpath = publish::manifest_path(&publish_dir, &removed.name);
            if mpath.exists() {
                let _ = std::fs::remove_file(&mpath);
            }
            println!(
                "removed publish target {:?} (files in {} were left untouched)",
                removed.name,
                removed.destination.display()
            );
            Ok(WRITTEN)
        }
        PublishAction::Status { name, verify } => {
            let store = Store::load_from(&store_path)?;
            let targets = select_targets(&store, name.as_deref(), name.is_none())?;
            let opts = RunOptions {
                dry_run: true,
                verify,
                ..Default::default()
            };
            for target in targets {
                let mpath = publish::manifest_path(&publish_dir, &target.name);
                let manifest = Manifest::load_from(&mpath, &target.name)?;
                let p = publish::plan(target, &manifest, &shared, &opts, None)?;
                print_plan(&p);
            }
            Ok(WRITTEN)
        }
        PublishAction::Run {
            name,
            all,
            dry_run,
            no_remove,
            verify,
            no_sidecars,
            sidecar_folder,
            xmp_sidecars,
            cpu,
        } => {
            let store = Store::load_from(&store_path)?;
            let targets = select_targets(&store, name.as_deref(), all)?;
            let opts = RunOptions {
                dry_run,
                no_remove,
                verify,
                no_sidecars,
                sidecar_folder,
                xmp_sidecars,
            };
            let index = greycard_library::Library::user_path();
            let mut worst = WRITTEN;

            for target in targets {
                let mpath = publish::manifest_path(&publish_dir, &target.name);
                let mut manifest = Manifest::load_from(&mpath, &target.name)?;
                let p = publish::plan(target, &manifest, &shared, &opts, index.clone())?;
                if dry_run {
                    print_plan(&p);
                }
                let lent = if dry_run || p.to_export.is_empty() {
                    Err("no frames to export".into())
                } else {
                    crate::export::lent(cpu)
                };
                let outcome = publish::run(
                    p,
                    &mut manifest,
                    (!dry_run).then_some(mpath.as_path()),
                    &opts,
                    lent,
                );
                eprintln!("{}", outcome.line);
                for (path, err) in &outcome.failed {
                    eprintln!("  failed: {path}: {err}");
                }
                worst = combine_codes(worst, outcome.code());
            }
            Ok(worst)
        }
    }
}

fn select_targets<'a>(store: &'a Store, name: Option<&str>, all: bool) -> Result<Vec<&'a Target>> {
    if all {
        anyhow::ensure!(
            !store.targets.is_empty(),
            "no publish targets configured (use `greycard publish add` first)"
        );
        return Ok(store.targets.iter().collect());
    }
    let Some(name) = name else {
        anyhow::bail!("give a publish target name, or pass --all");
    };
    let target = store
        .get(name)
        .with_context(|| format!("no publish target named {name:?}"))?;
    Ok(vec![target])
}

fn print_plan(plan: &PublishPlan) {
    println!(
        "{}: {} -> {}",
        plan.target.name,
        plan.target.source.display(),
        plan.target.destination.display()
    );
    for pf in &plan.to_export {
        let tag = match pf.action {
            FrameAction::Add => "+",
            FrameAction::Update => "~",
        };
        println!("  {tag} {}", pf.rel_out);
    }
    for rem in &plan.removals {
        println!("  - {}", rem.rel_out);
    }
    for (src, why) in &plan.unready {
        println!("  ! {src}: {why}");
    }
    println!(
        "  summary: {} to add, {} to update, {} to remove, {} unchanged",
        plan.add_count(),
        plan.update_count(),
        plan.removals.len(),
        plan.unchanged.len()
    );
    if !plan.stale_kept.is_empty() {
        let n = plan.stale_kept.len();
        let word = if n == 1 { "file" } else { "files" };
        println!("  note: {n} stale {word} left (remove is off)");
    }
}

fn combine_codes(a: u8, b: u8) -> u8 {
    if a == FAILED || b == FAILED {
        FAILED
    } else if a == LEFT_OUT || b == LEFT_OUT {
        LEFT_OUT
    } else {
        WRITTEN
    }
}

fn absolutize(path: PathBuf) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}
