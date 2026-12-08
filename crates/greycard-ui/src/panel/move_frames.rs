//! Move to folder: the selected frames moved to a chosen folder with
//! their sidecars, XMPs, and camera companion JPEGs, off the window's
//! thread so cross-device moves never stall the UI.
//!
//! Disk operations live in [`crate::move_frames`]; this module handles
//! the folder chooser, drag-and-drop onto folders and roots, the in-flight
//! guard (including preserving edits made while a move is running and
//! waiting cleanly at window close), progress updates, and updating the
//! index, stacks, and browser list when the move lands.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use slint::ComponentHandle;

use crate::move_frames::{self, MoveOptions, MoveResult};
use crate::panel::browser::{chosen_frames, file_name, rebuild_browser};
use crate::panel::cull::drop_files;
use crate::panel::edit::{read_edit, save_edit};
use crate::sort::View;
use crate::worker::Worker;
use crate::{App, Shared, State, chooser, tr};

/// How long window close waits for the current frame of an in-flight move
/// to finish before giving up.
const CLOSE_WAIT: Duration = Duration::from_secs(15);

/// State of a move job currently running off the window's thread.
pub(crate) struct InFlight {
    /// Source paths handed to the background thread.
    pub(crate) planned: HashSet<PathBuf>,
    /// Source paths edited in memory while the move was running; flushed
    /// to disk at their new (or old, if skipped) paths when the move lands.
    pub(crate) dirty: HashSet<PathBuf>,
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
/// so [`land`] flushes its sidecar once the file reaches its destination.
pub(crate) fn mark_dirty(st: &mut State, file: usize) {
    if let Some(m) = st.sheets.moving.as_mut()
        && let Some(path) = st.files.get(file)
        && m.planned.contains(path)
    {
        m.dirty.insert(path.clone());
    }
}

/// Called on window close: if a move is running, cancel remaining frames,
/// keep the window open until the current frame lands cleanly, and close
/// automatically in [`land`] (with a safety timeout).
pub(crate) fn close_asked(st: &mut State, app: &App) -> bool {
    let Some(m) = st.sheets.moving.as_mut() else {
        return false;
    };
    m.cancel.store(true, Ordering::Relaxed);
    m.closing = true;
    app.set_status(tr!("finishing the move... the window closes once it has landed").into());
    slint::Timer::single_shot(CLOSE_WAIT, move || {
        let Some(state) = crate::STATE.with(|s| s.borrow().clone()) else {
            return;
        };
        let closing = state
            .borrow()
            .sheets
            .moving
            .as_ref()
            .is_some_and(|m| m.closing);
        if closing {
            tracing::warn!(
                "move: had not landed after {:.0} s; closing without it",
                CLOSE_WAIT.as_secs_f64()
            );
            let _ = slint::quit_event_loop();
        }
    });
    true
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
    let dest_c = dunce::canonicalize(&dest).unwrap_or_else(|_| dest.clone());
    let dest_offline = st.views.library.offline.iter().any(|r| {
        let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
        dest.starts_with(r) || dest_c.starts_with(&rc)
    });
    if dest_offline {
        app.set_status(tr!("that folder is offline").into());
        return;
    }
    let frames = drag_frames(st, source_row);
    if frames.is_empty() {
        app.set_status(tr!("no frame to move").into());
        return;
    }
    start_move(st, app, worker, frames, dest);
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
    let dest = PathBuf::from(root_path);
    let dest_c = dunce::canonicalize(&dest).unwrap_or_else(|_| dest.clone());
    let dest_offline = st.views.library.offline.iter().any(|r| {
        let rc = dunce::canonicalize(r).unwrap_or_else(|_| r.clone());
        dest.starts_with(r) || dest_c.starts_with(&rc)
    });
    if dest_offline {
        app.set_status(tr!("that folder is offline").into());
        return;
    }
    let frames = drag_frames(st, source_row);
    if frames.is_empty() {
        app.set_status(tr!("no frame to move").into());
        return;
    }
    start_move(st, app, worker, frames, dest);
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
    fn run(self) -> (PathBuf, MoveResult) {
        #[allow(clippy::needless_update)]
        let opts = MoveOptions {
            far: self.far,
            cancel: Some(&self.cancel),
            done: Some(&self.done),
            bytes: Some(&self.bytes),
            beat: &|| {},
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
        dirty: HashSet::new(),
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

#[cfg(not(test))]
fn send_off(app: &App, job: Job) -> bool {
    let app_weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard move".into())
        .spawn(move || {
            let (dest, result) = job.run();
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
    // dropping sheets.moving, so save_edit records it in memory and marks
    // the moving frame dirty for flushing at its destination below.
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
    let (dirty, closing) = match in_flight {
        Some(m) => (m.dirty, m.closing),
        None => (HashSet::new(), false),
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
    if !dirty.is_empty() {
        let moved_map: HashMap<&Path, &Path> = result
            .moved
            .iter()
            .map(|(from, to)| (from.as_path(), to.as_path()))
            .collect();
        for from in &dirty {
            let Some(&i) = index_by_path.get(from) else {
                continue;
            };
            if let Some(&to) = moved_map.get(from.as_path()) {
                st.move_file(i, to.to_path_buf());
                crate::sidecars::write_file(st, i);
                st.move_file(i, from.clone());
            } else {
                crate::sidecars::write_file(st, i);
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

    // Tell the indexer about the moves first so catalog rows keep their IDs
    // (preserving versions, keywords, and looks), then ask for folder passes
    // on every touched folder so tree counts and views update immediately.
    if let Some(indexer) = &st.views.index {
        indexer.moved(
            result
                .moved
                .iter()
                .cloned()
                .chain(result.companions.iter().cloned())
                .collect(),
        );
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

        let _ = std::fs::remove_dir_all(&root);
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

        let _ = std::fs::remove_dir_all(&root);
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

        let _ = std::fs::remove_dir_all(&root);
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

        let _ = std::fs::remove_dir_all(&root);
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
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains(&a));
        }

        land_all(&mut state.borrow_mut(), &app, &worker);

        let moved_a = dst.join("A.CR3");
        assert!(moved_a.exists());
        let loaded = Sidecar::load(&moved_a, &greycard_edit::Edit::default())
            .unwrap()
            .expect("sidecar flushed at destination");
        assert_eq!(loaded.meta.rating, 5);
        assert_eq!(state.borrow().files, vec![b]);

        let _ = std::fs::remove_dir_all(&root);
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
        std::fs::rename(&a, &moved_a).unwrap();
        let res = MoveResult {
            moved: vec![(a.clone(), moved_a)],
            sidecars: 0,
            companions: Vec::new(),
            companions_left: Vec::new(),
            sidecars_left: vec![(
                Sidecar::path_in(&a, Placement::Beside),
                "disk full".to_string(),
            )],
            skipped: Vec::new(),
            canceled: false,
        };
        land(&mut state.borrow_mut(), &app, &worker, dst.clone(), res);
        let status = app.get_status().to_string();
        assert!(
            status.contains("sidecar stayed behind") && status.contains("disk full"),
            "status should warn about stranded sidecar, got: {status}"
        );

        let _ = std::fs::remove_dir_all(&root);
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
            assert!(st.sheets.moving.as_ref().unwrap().dirty.contains(&a));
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

        let _ = std::fs::remove_dir_all(&root);
    }
}
