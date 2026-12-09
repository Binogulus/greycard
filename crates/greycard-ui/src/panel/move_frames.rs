//! Move to folder: the selected frames moved to a chosen folder with
//! their sidecars, XMPs, and camera companion JPEGs, off the window's
//! thread so cross-device moves never stall the UI.
//!
//! Disk operations live in [`crate::move_frames`]; this module handles
//! the folder chooser, drag-and-drop onto folders and roots (confirming
//! drops that cross drives), the in-flight guard (including snapshotting
//! edits made while a move is running so they survive folder switches and
//! waiting cleanly at window close), per-frame catalog recording, progress
//! updates, and updating the index, stacks, and browser list when the move
//! lands.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use greycard_edit::{Placement, Sidecar};
use greycard_edit_io::xmp;
use slint::ComponentHandle;

use crate::move_frames::{self, MoveOptions, MoveResult};
use crate::panel::browser::{camera_tag, chosen_frames, file_name, rebuild_browser};
use crate::panel::cull::drop_files;
use crate::panel::edit::{read_edit, save_edit};
use crate::sort::View;
use crate::worker::Worker;
use crate::{App, Shared, State, chooser, tr};

/// Snapshot of a moving frame's in-memory sidecar state, captured whenever
/// the user edits or rates a frame while its move is in flight so the edit
/// still reaches disk even if the user opens another folder before the move
/// lands.
pub(crate) struct PendingSave {
    sidecar: Sidecar,
    placement: Placement,
    xmp_sidecars: bool,
    turn: Option<xmp::Turn>,
    taken: Option<String>,
}

/// A cross-drive drag-and-drop waiting for the user's answer on the
/// confirmation sheet.
pub(crate) struct PendingConfirm {
    pub(crate) frames: Vec<PathBuf>,
    pub(crate) dest: PathBuf,
}

/// State of a move job currently running off the window's thread.
pub(crate) struct InFlight {
    /// Source paths handed to the background thread.
    pub(crate) planned: HashSet<PathBuf>,
    /// Source paths edited in memory while the move was running, with a
    /// snapshot of their sidecar so [`land`] can flush them even if the
    /// user switched to another folder in the meantime.
    pub(crate) dirty: HashMap<PathBuf, PendingSave>,
    /// Source paths already reported to `indexer.moved` as individual
    /// frames landed.
    pub(crate) recorded: HashSet<PathBuf>,
    /// Cooperative cancel flag checked between frames.
    pub(crate) cancel: Arc<AtomicBool>,
    /// True when the user asked to close the window while the move was
    /// running; `land` quits the event loop once the current frame lands.
    pub(crate) closing: bool,
    /// Periodic timer updating the status line during multi-frame moves.
    _progress: slint::Timer,
}

/// Whether file `file`'s sidecar is held by an in-flight move.
pub(crate) fn held_file(st: &State, file: usize) -> bool {
    st.sheets
        .moving
        .as_ref()
        .is_some_and(|m| st.files.get(file).is_some_and(|f| m.planned.contains(f)))
}

/// Record that `file` was edited in memory while held by an in-flight move,
/// snapshotting its sidecar so [`land`] flushes the edit once the file
/// reaches its destination, even if the user opens another folder first.
pub(crate) fn mark_dirty(st: &mut State, file: usize) {
    let Some(path) = st.files.get(file).cloned() else {
        return;
    };
    let is_planned = st
        .sheets
        .moving
        .as_ref()
        .is_some_and(|m| m.planned.contains(&path));
    if !is_planned {
        return;
    }
    let Some(sidecar) = st.sidecars.get(file).cloned() else {
        return;
    };
    let turn = st
        .file_cell(file)
        .and_then(|c| camera_tag(st, c))
        .map(|o| xmp::Turn::new(o, sidecar.xmp_turn()));
    let taken = crate::panel::time_shift::camera_time(st, file);
    let snapshot = PendingSave {
        sidecar,
        placement: st.window.placement,
        xmp_sidecars: st.window.xmp_sidecars,
        turn,
        taken,
    };
    if let Some(m) = st.sheets.moving.as_mut() {
        m.dirty.insert(path, snapshot);
    }
}

/// Called on window close: if a move is running, cancel remaining frames
/// and keep the window open until the frame in hand lands cleanly, so
/// moved frames reach the catalog and no temporary files are left behind.
pub(crate) fn close_asked(st: &mut State, app: &App) -> bool {
    let Some(m) = st.sheets.moving.as_mut() else {
        return false;
    };
    m.cancel.store(true, Ordering::Relaxed);
    m.closing = true;
    app.set_status(tr!("finishing the move... the window closes once it has landed").into());
    true
}

/// Check that `dest` is allowed as a move destination: never inside an
/// archive root, and when library roots are configured, always inside one
/// of the non-archive roots so moved frames stay in the library with their
/// catalog rows.
fn dest_allowed(st: &State, dest: &Path) -> Result<(), String> {
    let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    let archives = st.views.library.roots.archives();
    let in_archive = archives.iter().any(|r| {
        let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
        dest.starts_with(r) || dest_c.starts_with(&rc)
    });
    if in_archive {
        return Err(tr!("frames cannot be moved into an archive root"));
    }
    let roots = st.views.library.roots.list();
    if !roots.is_empty() {
        let in_root = roots.iter().any(|r| {
            if archives.contains(r) {
                return false;
            }
            let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
            dest.starts_with(r) || dest_c.starts_with(&rc)
        });
        if !in_root {
            return Err(tr!("destination is outside the library roots"));
        }
    }
    Ok(())
}

/// Whether `dest` falls under an offline root.
fn dest_is_offline(st: &State, dest: &Path) -> bool {
    let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    st.views.library.offline.iter().any(|r| {
        let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
        dest.starts_with(r) || dest_c.starts_with(&rc)
    })
}

/// Whether moving any of `frames` into `dest` crosses drives or filesystems.
fn crosses_drives(frames: &[PathBuf], dest: &Path) -> bool {
    frames.iter().any(|f| {
        let parent = f
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        crate::import::same_device(parent, dest) == Some(false)
    })
}

/// Open the confirmation sheet for a cross-drive drag-and-drop.
fn open_confirm(st: &mut State, app: &App, frames: Vec<PathBuf>, dest: PathBuf) {
    let n = frames.len();
    let shown_dest = dunce::simplified(&dest).display().to_string();
    let title = tr!("Move {n} frame to another drive?" | "Move {n} frames to another drive?" % n);
    let note = tr!(
        "Moving across drives copies and verifies each file before removing the original, and cannot be undone."
    );
    st.sheets.move_confirm = Some(PendingConfirm { frames, dest });
    app.set_move_confirm_title(title.into());
    app.set_move_confirm_dest(shown_dest.into());
    app.set_move_confirm_note(note.into());
    app.set_move_confirm_open(true);
}

/// Handle the user's answer on the cross-drive move confirmation sheet.
pub(crate) fn confirm_answered(st: &mut State, app: &App, worker: &Worker, confirmed: bool) {
    app.set_move_confirm_open(false);
    let Some(pending) = st.sheets.move_confirm.take() else {
        return;
    };
    if confirmed {
        start_move(st, app, worker, pending.frames, pending.dest);
    } else {
        app.set_status(tr!("move canceled").into());
    }
}

/// Ask the user for a destination folder and move the chosen frames there.
pub(crate) fn ask(app: &App, state: &Rc<Shared>, _worker: &Rc<Worker>) {
    let (frames, start) = {
        let st = state.borrow();
        if st.sheets.deleting.is_some() {
            app.set_status(tr!("a delete is still under way").into());
            return;
        }
        if st.sheets.moving.is_some() {
            app.set_status(tr!("a move is still under way").into());
            return;
        }
        let indices: Vec<usize> = st
            .files_of(&chosen_frames(&st))
            .into_iter()
            .filter(|&i| !crate::rows::file_is_offline(&st, i))
            .collect();
        if indices.is_empty() {
            app.set_status(tr!("no frame to move").into());
            return;
        }
        let frames: Vec<PathBuf> = indices
            .iter()
            .filter_map(|&i| st.files.get(i).cloned())
            .collect();
        let start = frames
            .first()
            .and_then(|f| f.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        (frames, start)
    };

    let app_weak = app.as_weak();
    app.set_status(tr!("choosing a folder to move to...").into());
    chooser::choose_folder(tr!("Move to folder"), start, move |chosen| {
        let app_weak = app_weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (Some(state), Some(worker)) = (
                crate::STATE.with(|s| s.borrow().clone()),
                crate::WORKER.with(|w| w.borrow().clone()),
            ) else {
                return;
            };
            match chosen {
                Ok(Some(dest)) => start_move(&mut state.borrow_mut(), &app, &worker, frames, dest),
                Ok(None) => app.set_status(tr!("move canceled").into()),
                Err(e) => {
                    tracing::warn!("file chooser: {e:#}");
                    app.set_status(chooser::chooser_failed(&e).into());
                }
            }
        });
    });
}

/// Resolve the files that dragging display row `source_row` would move:
/// the whole selection when `source_row` is part of it, otherwise that
/// single frame, skipping offline files.
fn drag_frames(st: &State, source_row: i32) -> Vec<PathBuf> {
    let Ok(row) = usize::try_from(source_row) else {
        return Vec::new();
    };
    let Some(&cell) = st.views.shown.get(row) else {
        return Vec::new();
    };
    let chosen = chosen_frames(st);
    let indices: Vec<usize> = if chosen.contains(&cell) {
        st.files_of(&chosen)
    } else {
        st.file_at(cell).into_iter().collect()
    };
    indices
        .into_iter()
        .filter(|&i| !crate::rows::file_is_offline(st, i))
        .filter_map(|i| st.files.get(i).cloned())
        .collect()
}

/// How many frames dragging display row `source_row` would move, for the
/// floating drag badge.
pub(crate) fn drag_count(st: &State, source_row: i32) -> i32 {
    drag_frames(st, source_row).len().max(1) as i32
}

/// Common entry point for drag-and-drop onto a folder or root: validates
/// the destination and asks for confirmation before starting a cross-drive
/// copy.
fn handle_drop(st: &mut State, app: &App, worker: &Worker, source_row: i32, dest: PathBuf) {
    if st.sheets.deleting.is_some() {
        app.set_status(tr!("a delete is still under way").into());
        return;
    }
    if st.sheets.moving.is_some() {
        app.set_status(tr!("a move is still under way").into());
        return;
    }
    if dest_is_offline(st, &dest) {
        app.set_status(tr!("that folder is offline").into());
        return;
    }
    if let Err(why) = dest_allowed(st, &dest) {
        app.set_status(why.into());
        return;
    }
    let frames = drag_frames(st, source_row);
    if frames.is_empty() {
        app.set_status(tr!("no frame to move").into());
        return;
    }
    if crosses_drives(&frames, &dest) {
        open_confirm(st, app, frames, dest);
    } else {
        start_move(st, app, worker, frames, dest);
    }
}

/// Handle dropping a dragged frame (or selection) onto row `folder_row`
/// of the folder tree.
pub(crate) fn drop_on_folder(
    st: &mut State,
    app: &App,
    worker: &Worker,
    source_row: i32,
    folder_row: i32,
) {
    let Some(dest) = crate::tree::row_folder(st, folder_row) else {
        return;
    };
    handle_drop(st, app, worker, source_row, dest);
}

/// Handle dropping a dragged frame (or selection) directly onto a root
/// row in ROOTS, moving the frames into that root's directory.
pub(crate) fn drop_on_root(
    st: &mut State,
    app: &App,
    worker: &Worker,
    source_row: i32,
    root_path: &str,
) {
    if root_path.is_empty() {
        return;
    }
    handle_drop(st, app, worker, source_row, PathBuf::from(root_path));
}

/// A move handed to its background thread.
pub(crate) struct Job {
    chosen: Vec<PathBuf>,
    listed: Vec<PathBuf>,
    dest: PathBuf,
    apart: bool,
    far: bool,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicUsize>,
    bytes: Arc<AtomicU64>,
}

impl Job {
    fn run_with(self, on_moved: move_frames::OnMoved<'_>) -> (PathBuf, MoveResult) {
        #[allow(clippy::needless_update)]
        let opts = MoveOptions {
            far: self.far,
            cancel: Some(&self.cancel),
            done: Some(&self.done),
            bytes: Some(&self.bytes),
            beat: &|| {},
            on_moved,
            ..MoveOptions::default()
        };
        let res = move_frames::move_to_folder_with(
            &self.chosen,
            &self.listed,
            &self.dest,
            self.apart,
            &opts,
        );
        (self.dest, res)
    }

    #[cfg(test)]
    fn run(self) -> (PathBuf, MoveResult) {
        self.run_with(&|_| {})
    }
}

/// Start moving `frames` into `dest` on a background thread.
pub(crate) fn start_move(
    st: &mut State,
    app: &App,
    _worker: &Worker,
    frames: Vec<PathBuf>,
    dest: PathBuf,
) {
    if st.sheets.deleting.is_some() {
        app.set_status(tr!("a delete is still under way").into());
        return;
    }
    if st.sheets.moving.is_some() {
        app.set_status(tr!("a move is still under way").into());
        return;
    }
    if dest_is_offline(st, &dest) {
        app.set_status(tr!("that folder is offline").into());
        return;
    }
    if let Err(why) = dest_allowed(st, &dest) {
        app.set_status(why.into());
        return;
    }
    if frames.is_empty() {
        app.set_status(tr!("no frame to move").into());
        return;
    }
    // Flush any pending develop save for the currently open frame before
    // moving its sidecar, just as delete::confirm does.
    if st.develop.save_timer.running()
        && st
            .current
            .and_then(|c| st.path_at(c))
            .is_some_and(|p| frames.iter().any(|f| f == p))
    {
        st.develop.save_timer.stop();
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        save_edit(st, edit);
    }
    crate::panel::saves::finish(st, None);

    let n = frames.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicUsize::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let far = greycard_ui::mounts::remote(&dest).is_some();

    let progress = slint::Timer::default();
    if n > 1 {
        let done_c = done.clone();
        let app_weak = app.as_weak();
        progress.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(200),
            move || {
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                let k = done_c.load(Ordering::Relaxed);
                if k > 0 && k < n {
                    app.set_status(
                        tr!("moving {done} of {total} frames...", done = k, total = n).into(),
                    );
                }
            },
        );
    }

    st.sheets.moving = Some(InFlight {
        planned: frames.iter().cloned().collect(),
        dirty: HashMap::new(),
        recorded: HashSet::new(),
        cancel: cancel.clone(),
        closing: false,
        _progress: progress,
    });
    app.set_status(tr!("moving {n} frame..." | "moving {n} frames..." % n).into());

    let job = Job {
        chosen: frames,
        listed: st.files.clone(),
        dest,
        apart: st.views.jpegs_apart,
        far,
        cancel,
        done,
        bytes,
    };
    if !send_off(app, job) {
        st.sheets.moving = None;
        app.set_status(tr!("the move could not be started; nothing was moved").into());
    }
}

/// Record a single completed frame's `(from, to)` pairs in the catalog
/// immediately as it lands, so an interruption later in a long batch never
/// loses catalog rows for frames already moved.
#[cfg(not(test))]
fn record_moved_frame(st: &mut State, pairs: Vec<(PathBuf, PathBuf)>) {
    if pairs.is_empty() {
        return;
    }
    if let Some(m) = st.sheets.moving.as_mut() {
        for (from, _) in &pairs {
            m.recorded.insert(from.clone());
        }
    }
    if let Some(indexer) = &st.views.index {
        indexer.moved(pairs);
    }
}

#[cfg(not(test))]
fn send_off(app: &App, job: Job) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard move".into())
        .spawn(move || {
            let (dest, result) = job.run_with(&|pairs| {
                let pairs = pairs.to_vec();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
                        return;
                    };
                    record_moved_frame(&mut state.borrow_mut(), pairs);
                });
            });
            let _ = slint::invoke_from_event_loop(move || {
                let (Some(app), Some(state), Some(worker)) = (
                    app_weak.upgrade(),
                    crate::STATE.with(|s| s.borrow().clone()),
                    crate::WORKER.with(|w| w.borrow().clone()),
                ) else {
                    return;
                };
                land(&mut state.borrow_mut(), &app, &worker, dest, result);
            });
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!("move: {e}");
            false
        }
    }
}

#[cfg(test)]
fn send_off(_app: &App, job: Job) -> bool {
    tests::SENT.with(|s| s.borrow_mut().push(job));
    true
}

/// Flush a snapshotted sidecar directly to `target` when the user opened
/// another folder while the move was running and the frame is no longer in
/// `st.files`.
fn flush_detached_save(st: &State, target: &Path, mut pending: PendingSave) {
    if pending.xmp_sidecars {
        let taken = pending.taken;
        match xmp::save_dated(target, &pending.sidecar.meta, pending.turn, || taken) {
            Ok(Some(mark)) => pending.sidecar.xmp = Some(mark),
            Ok(None) => {}
            Err(e) => tracing::warn!("{}: xmp not written: {e}", file_name(target)),
        }
    }
    let stamp = greycard_edit::sync::Stamp::now();
    match pending
        .sidecar
        .save_checked_said(target, pending.placement, &stamp)
    {
        Ok(_) => {
            if let Some(indexer) = &st.views.index
                && let Some(dir) = target.parent()
            {
                indexer
                    .asker()
                    .changes(vec![greycard_library::Change::Folder(dir.to_path_buf())]);
            }
        }
        Err(greycard_edit::NotSaved { error, .. }) => {
            tracing::warn!("{}: sidecar not saved: {error}", file_name(target));
        }
    }
}

/// Whether `dest` falls inside the view currently shown in the browser.
fn dest_in_view(st: &State, dest: &Path) -> bool {
    let dest_c = dunce::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf());
    match &st.views.view {
        View::Folder => false,
        View::Branch { folder, deep, .. } => {
            if !deep {
                return false;
            }
            let folder_c = dunce::canonicalize(folder).unwrap_or_else(|_| folder.clone());
            dest_c.starts_with(&folder_c)
        }
        View::Roots(Some(root)) => {
            let root_c = dunce::canonicalize(root).unwrap_or_else(|_| root.clone());
            dest_c.starts_with(&root_c)
        }
        View::Roots(None) => {
            let archives = st.views.library.roots.archives();
            st.views.library.roots.list().iter().any(|r| {
                if archives.contains(r) {
                    return false;
                }
                let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
                dest_c.starts_with(&rc)
            })
        }
        View::Collection { .. } => true,
        View::Queue => false,
    }
}

/// Land a completed move on the window's thread: flush any edits made
/// while the move ran, update the index, stacks, and browser list, and
/// report what happened on the status line.
pub(crate) fn land(st: &mut State, app: &App, worker: &Worker, dest: PathBuf, result: MoveResult) {
    // Capture any develop adjustment still debouncing on save_timer before
    // dropping sheets.moving, so save_edit records it in memory and snapshots
    // the moving frame for flushing at its destination below.
    if st.develop.save_timer.running()
        && st.current.and_then(|c| st.path_at(c)).is_some_and(|p| {
            st.sheets
                .moving
                .as_ref()
                .is_some_and(|m| m.planned.contains(p))
        })
    {
        st.develop.save_timer.stop();
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        save_edit(st, edit);
    }

    let in_flight = st.sheets.moving.take();
    let (dirty, recorded, closing) = match in_flight {
        Some(m) => (m.dirty, m.recorded, m.closing),
        None => (HashMap::new(), HashSet::new(), false),
    };

    for (path, why) in &result.skipped {
        tracing::warn!("{} left where it is: {why}", file_name(path));
    }

    let shown_dest = dunce::simplified(&dest).display().to_string();
    let mut status = if result.moved.is_empty() {
        if result.canceled {
            tr!("move canceled")
        } else {
            tr!("nothing moved")
        }
    } else {
        let sidecars = tr!("{n} sidecar" | "{n} sidecars" % result.sidecars);
        tr!(
            "moved {n} frame{companions} and {sidecars} to {folder}"
                | "moved {n} frames{companions} and {sidecars} to {folder}" % result.moved.len(),
            companions = crate::delete::companion_words(result.companions.len()),
            sidecars = sidecars,
            folder = shown_dest
        )
    };
    if let Some((_, why)) = result.skipped.first() {
        status.push_str(&tr!(
            "; {n} left where it was ({why})"
                | "; {n} left where they were ({why}; the log has each)" % result.skipped.len(),
            why = why
        ));
    }
    if let Some((jpeg, why)) = result.companions_left.first() {
        status.push_str(&tr!(
            "; {n} camera JPEG stayed behind its raw ({name}: {why})"
                | "; {n} camera JPEGs stayed behind their raws ({name}: {why})"
                    % result.companions_left.len(),
            name = file_name(jpeg),
            why = why
        ));
    }
    if let Some((sc, why)) = result.sidecars_left.first() {
        status.push_str(&tr!(
            "; {n} sidecar stayed behind ({name}: {why})"
                | "; {n} sidecars stayed behind ({name}: {why})" % result.sidecars_left.len(),
            name = file_name(sc),
            why = why
        ));
    }
    if let Some((src, why)) = result.sources_left.first() {
        status.push_str(&tr!(
            "; {n} source file stayed behind ({name}: {why})"
                | "; {n} source files stayed behind ({name}: {why})" % result.sources_left.len(),
            name = file_name(src),
            why = why
        ));
    }
    if let Some((stranded, why)) = result.rollback_left.first() {
        status.push_str(&tr!(
            "; {n} file stayed at the destination after rollback failed ({name}: {why})"
                | "; {n} files stayed at the destination after rollback failed ({name}: {why})"
                    % result.rollback_left.len(),
            name = file_name(stranded),
            why = why
        ));
    }
    if result.canceled && !result.moved.is_empty() {
        status.push_str(&tr!("; stopped early"));
    }
    tracing::info!("move: {status}");

    // Build path -> index map once (O(m)) instead of linear scanning per
    // moved file (O(n * m)).
    let index_by_path: HashMap<PathBuf, usize> = st
        .files
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clone(), i))
        .collect();

    // Flush any edits/ratings/flags made in memory while the move was
    // running: moved frames are written at their new destination paths,
    // while skipped/unmoved frames are written at their original paths.
    // Frames no longer in `st.files` (because the user switched folders
    // during the move) are flushed directly from their snapshot.
    if !dirty.is_empty() {
        let moved_map: HashMap<&Path, &Path> = result
            .moved
            .iter()
            .map(|(from, to)| (from.as_path(), to.as_path()))
            .collect();
        for (from, pending) in dirty {
            let target = moved_map
                .get(from.as_path())
                .copied()
                .unwrap_or(from.as_path());
            if let Some(&i) = index_by_path.get(&from) {
                if target != from.as_path() {
                    st.move_file(i, target.to_path_buf());
                    crate::sidecars::write_file(st, i);
                    st.move_file(i, from);
                } else {
                    crate::sidecars::write_file(st, i);
                }
            } else {
                flush_detached_save(st, target, pending);
            }
        }
    }

    if result.moved.is_empty() {
        app.set_status(status.into());
        if closing {
            let _ = slint::quit_event_loop();
        }
        return;
    }

    // Tell the indexer about any moves not already recorded per-frame so
    // catalog rows keep their IDs (preserving versions, keywords, and looks),
    // then ask for folder passes on every touched folder so tree counts and
    // views update immediately.
    if let Some(indexer) = &st.views.index {
        let unrecorded: Vec<(PathBuf, PathBuf)> = result
            .moved
            .iter()
            .chain(result.companions.iter())
            .filter(|(from, _)| !recorded.contains(from))
            .cloned()
            .collect();
        if !unrecorded.is_empty() {
            indexer.moved(unrecorded);
        }
        let mut folders: Vec<PathBuf> = Vec::new();
        for (from, to) in &result.moved {
            for dir in [from.parent(), to.parent()].into_iter().flatten() {
                if !folders.iter().any(|f| f == dir) {
                    folders.push(dir.to_path_buf());
                }
            }
        }
        if !folders.is_empty() {
            indexer.asker().changes(
                folders
                    .into_iter()
                    .map(greycard_library::Change::Folder)
                    .collect(),
            );
        }
    }

    let matched: Vec<(usize, PathBuf)> = result
        .moved
        .iter()
        .filter_map(|(from, to)| index_by_path.get(from).map(|&i| (i, to.clone())))
        .collect();

    if matched.is_empty() {
        app.set_status(status.into());
    } else if dest_in_view(st, &dest) {
        let indices: Vec<usize> = matched.iter().map(|(i, _)| *i).collect();
        // Stacks are per-folder, so moved frames leave their old folder's stack.
        crate::stacks::left_files(st, &indices);
        for (i, to) in matched {
            st.move_file(i, to);
        }
        crate::tree::loose_changed(st, app);
        let _ = rebuild_browser(st, app);
        app.set_status(status.into());
    } else {
        let gone: Vec<usize> = matched.into_iter().map(|(i, _)| i).collect();
        drop_files(st, app, worker, &gone, status);
    }

    if closing {
        let _ = slint::quit_event_loop();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::testing::{state_for, window};
    use greycard_edit::{Placement, Sidecar};

    thread_local! {
        pub(super) static SENT: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-panel-move-{}-{}-{}",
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

    fn land_all(st: &mut State, app: &App, worker: &Worker) {
        let jobs: Vec<Job> = SENT.with(|s| std::mem::take(&mut *s.borrow_mut()));
        for job in jobs {
            let (dest, res) = job.run();
            land(st, app, worker, dest, res);
        }
    }

    #[test]
    fn moving_a_frame_from_folder_view_moves_file_and_sidecar_and_drops_it_from_list() {
        let root = scratch("folder-view");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();
        let a_gcd = Sidecar::path_in(&a, Placement::Beside);
        std::fs::write(&a_gcd, b"sidecar-a").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone()],
            dst.clone(),
        );
        assert!(state.borrow().sheets.moving.is_some());
        assert!(held_file(&state.borrow(), 0));

        land_all(&mut state.borrow_mut(), &app, &worker);
        let st = state.borrow();
        assert!(st.sheets.moving.is_none());
        assert!(!a.exists());
        assert!(!a_gcd.exists());
        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        assert!(Sidecar::path_in(&moved_a, Placement::Beside).exists());
        assert_eq!(st.files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn moving_a_frame_in_collection_view_keeps_it_listed_at_new_path() {
        let root = scratch("collection-view");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        state.borrow_mut().views.view = View::Collection { id: "col-1".into() };

        start_move(
            &mut state.borrow_mut(),
            &app,
            &worker,
            vec![a.clone()],
            dst.clone(),
        );
        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        assert!(!a.exists());
        assert_eq!(state.borrow().files, vec![moved_a, b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn dropping_selected_or_unselected_frame_onto_folder_row_moves_right_set() {
        let root = scratch("drop-tree");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        let c = src.join("C.CR3");
        for f in [&a, &b, &c] {
            std::fs::write(f, b"raw").unwrap();
        }
        std::fs::write(Sidecar::path_in(&a, Placement::Beside), b"gcd-a").unwrap();
        std::fs::write(Sidecar::path_in(&b, Placement::Beside), b"gcd-b").unwrap();

        let app = window(3);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone(), c.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = rebuild_browser(&mut st, &app);
            crate::tree::push_row_for_test(&st, dst.clone());
            st.current = Some(0);
            st.views.picked.push(0);
            st.views.picked.push(1);
            assert_eq!(drag_count(&st, 0), 2);
            assert_eq!(drag_count(&st, 2), 1);

            st.views.library.offline.insert(dst.clone());
            drop_on_folder(&mut st, &app, &worker, 0, 0);
            assert!(st.sheets.moving.is_none());

            st.views.library.offline.remove(&dst);
            drop_on_folder(&mut st, &app, &worker, 0, 0);
            assert!(st.sheets.moving.is_some());
        }

        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(dst.join("A.CR3").exists());
        assert!(dst.join("B.CR3").exists());
        assert!(Sidecar::path_in(&dst.join("A.CR3"), Placement::Beside).exists());
        assert!(Sidecar::path_in(&dst.join("B.CR3"), Placement::Beside).exists());
        assert!(c.exists());
        assert_eq!(state.borrow().files, vec![c]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn dropping_onto_root_and_spring_loading_preview_work() {
        let root = scratch("drop-root");
        let root_a = root.join("root_a");
        let root_b = root.join("root_b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        let a = root_a.join("A.CR3");
        let b = root_a.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();
        std::fs::write(Sidecar::path_in(&a, Placement::Beside), b"gcd-a").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = rebuild_browser(&mut st, &app);
            st.current = Some(0);

            assert!(crate::tree::shown_for(&st).is_none());
            crate::tree::spring_root(&mut st, &app, &root_b);
            assert_eq!(
                crate::tree::shown_for(&st),
                Some((root_b.as_path(), root_b.as_path()))
            );
            crate::tree::clear_spring_root(&mut st, &app);
            assert!(crate::tree::shown_for(&st).is_none());

            drop_on_root(&mut st, &app, &worker, 0, &root_b.to_string_lossy());
            assert!(st.sheets.moving.is_some());
        }

        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(!a.exists());
        assert!(root_b.join("A.CR3").exists());
        assert!(Sidecar::path_in(&root_b.join("A.CR3"), Placement::Beside).exists());
        assert_eq!(state.borrow().files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn edits_made_during_in_flight_move_are_flushed_at_destination() {
        let root = scratch("edit-in-flight");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());
            // Edit rating while A is in flight; write_file must hold off on
            // disk write but record A as dirty.
            st.sidecars[0].meta.rating = 5;
            crate::sidecars::write_file(&mut st, 0);
            assert!(!Sidecar::path_in(&a, Placement::Beside).exists());
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains_key(&a));
        }

        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination");
        assert_eq!(loaded.meta.rating, 5);
        assert_eq!(state.borrow().files, vec![b]);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn rejects_are_blocked_while_move_is_in_flight_and_sidecars_left_warns_user() {
        let root = scratch("guards-and-warn");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.sidecars[1].meta.flag = greycard_edit::meta::Flag::Reject;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            // Concurrent ask_rejects and move_rejects are refused.
            crate::panel::cull::ask_rejects(&st, &app);
            assert!(!app.get_rejects_open());
            assert_eq!(app.get_status(), "a move is still under way");

            crate::panel::cull::move_rejects(&mut st, &app, &worker);
            assert!(
                b.exists(),
                "rejected frame must stay untouched while moving"
            );
        }

        // Discard queued job and land a synthetic result with a failed sidecar
        // to verify the status bar reports sidecars_left instead of silent success.
        SENT.with(|s| s.borrow_mut().clear());
        let moved_a = dst.join("A.CR3");
        greycard_core::testing::rename_retry(&a, &moved_a);
        let res = MoveResult {
            moved: vec![(a.clone(), moved_a)],
            sidecars_left: vec![(
                Sidecar::path_in(&a, Placement::Beside),
                "disk full".to_string(),
            )],
            ..MoveResult::default()
        };
        land(&mut state.borrow_mut(), &app, &worker, dst.clone(), res);
        let status = app.get_status().to_string();
        assert!(
            status.contains("sidecar stayed behind") && status.contains("disk full"),
            "status should warn about stranded sidecar, got: {status}"
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn develop_edits_via_save_edit_and_pending_save_timer_survive_move() {
        let root = scratch("save-edit-in-flight");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        let b = src.join("B.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&b, b"raw-b").unwrap();

        // 1. Direct save_edit during an in-flight move marks A dirty via
        //    save_sidecar_if_writable and flushes the exposure edit at dst.
        let app = window(2);
        let (state, worker) = state_for(&app, vec![a.clone(), b.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            st.current = Some(0);
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            let mut edit = greycard_edit::Edit::default();
            edit.light.exposure = 1.25;
            save_edit(&mut st, edit);
            assert!(
                !Sidecar::path_in(&a, Placement::Beside).exists(),
                "must not write to source while moving"
            );
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains_key(&a));
        }
        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination after save_edit");
        assert!(
            (loaded.current().light.exposure - 1.25).abs() < 1e-4,
            "exposure edit should survive move, got {}",
            loaded.current().light.exposure
        );

        // 2. A slider change still sitting on save_timer when land() runs is
        //    flushed before moving.take() and written at destination.
        let app2 = window(2);
        let (state2, worker2) = state_for(&app2, vec![b.clone(), moved_a.clone()]);
        {
            let mut st = state2.borrow_mut();
            st.window.write_sidecars = true;
            st.current = Some(0);
            start_move(&mut st, &app2, &worker2, vec![b.clone()], dst.clone());

            app2.set_light_enabled(true);
            app2.set_exposure(0.75);
            st.develop.save_timer.start(
                slint::TimerMode::SingleShot,
                Duration::from_secs(10),
                || {},
            );
        }
        land_all(&mut state2.borrow_mut(), &app2, &worker2);

        let moved_b = dst.join("B.CR3");
        let loaded_b = Sidecar::load(&moved_b, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination from pending save_timer");
        assert!(
            (loaded_b.current().light.exposure - 0.75).abs() < 1e-4,
            "pending save_timer exposure should survive move, got {}",
            loaded_b.current().light.exposure
        );

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn held_edit_survives_switching_to_another_folder_before_move_lands() {
        let root = scratch("folder-switch-dirty");
        let src = root.join("src");
        let dst = root.join("dest");
        let other = root.join("other");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        let a = src.join("A.CR3");
        let c = other.join("C.CR3");
        std::fs::write(&a, b"raw-a").unwrap();
        std::fs::write(&c, b"raw-c").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            start_move(&mut st, &app, &worker, vec![a.clone()], dst.clone());

            // Rate A while it is moving, then switch st.files to `other`
            // before the move lands so A is no longer in the open folder.
            st.sidecars[0].meta.rating = 4;
            crate::sidecars::write_file(&mut st, 0);
            st.files = vec![c.clone()];
            st.sidecars = vec![Sidecar::default()];
        }

        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("held edit flushed at destination even after switching folders");
        assert_eq!(loaded.meta.rating, 4);

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn archive_roots_and_folders_outside_library_roots_are_refused() {
        let root = scratch("root-bounds");
        let lib_a = root.join("lib_a");
        let lib_b = root.join("lib_b");
        let archive = root.join("archive");
        let outside = root.join("outside");
        std::fs::create_dir_all(&lib_a).unwrap();
        std::fs::create_dir_all(&lib_b).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let a = lib_a.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            let _ = st.views.library.roots.add(&lib_a).unwrap();
            let _ = st.views.library.roots.add(&lib_b).unwrap();
            let _ = st.views.library.roots.add(&archive).unwrap();
            let archive_root = st.views.library.roots.list().last().unwrap().clone();
            assert!(st.views.library.roots.set_archive(&archive_root, true));

            // Moving into an archive root is refused.
            start_move(&mut st, &app, &worker, vec![a.clone()], archive.clone());
            assert!(st.sheets.moving.is_none());
            assert_eq!(
                app.get_status(),
                "frames cannot be moved into an archive root"
            );

            // Moving outside all library roots is refused.
            start_move(&mut st, &app, &worker, vec![a.clone()], outside.clone());
            assert!(st.sheets.moving.is_none());
            assert_eq!(app.get_status(), "destination is outside the library roots");

            // Moving into another non-archive library root succeeds.
            start_move(&mut st, &app, &worker, vec![a.clone()], lib_b.clone());
            assert!(st.sheets.moving.is_some());
        }
        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(lib_b.join("A.CR3").exists());

        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn cross_drive_confirm_sheet_starts_move_on_confirm_and_cancels_on_decline() {
        let root = scratch("cross-drive-confirm");
        let src = root.join("src");
        let dst = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let a = src.join("A.CR3");
        std::fs::write(&a, b"raw-a").unwrap();

        let app = window(1);
        let (state, worker) = state_for(&app, vec![a.clone()]);
        {
            let mut st = state.borrow_mut();
            open_confirm(&mut st, &app, vec![a.clone()], dst.clone());
            assert!(app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_some());

            // Declining closes the sheet and starts nothing.
            confirm_answered(&mut st, &app, &worker, false);
            assert!(!app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_none());
            assert!(st.sheets.moving.is_none());
            assert_eq!(app.get_status(), "move canceled");

            // Confirming closes the sheet and starts the move.
            open_confirm(&mut st, &app, vec![a.clone()], dst.clone());
            confirm_answered(&mut st, &app, &worker, true);
            assert!(!app.get_move_confirm_open());
            assert!(st.sheets.move_confirm.is_none());
            assert!(st.sheets.moving.is_some());
        }
        land_all(&mut state.borrow_mut(), &app, &worker);
        assert!(dst.join("A.CR3").exists());

        greycard_core::testing::remove_dir_retry(&root);
    }
}
