//! Move to folder: the selected frames moved to a chosen folder with
//! their sidecars, XMPs, and camera companion JPEGs, off the window's
//! thread so cross-device moves never stall the UI.
//!
//! Disk operations live in [`crate::move_frames`]; this module handles
//! the folder chooser, the in-flight guard, the background thread, and
//! updating the index, stacks, and browser list when the move lands.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::ComponentHandle;

use crate::move_frames::{self, MoveResult};
use crate::panel::browser::{chosen_frames, file_name, rebuild_browser};
use crate::panel::cull::drop_files;
use crate::sort::View;
use crate::worker::Worker;
use crate::{App, Shared, State, chooser, tr};

/// Whether file `file`'s sidecar is held by an in-flight move.
pub(crate) fn held_file(st: &State, file: usize) -> bool {
    st.sheets
        .moving
        .as_ref()
        .is_some_and(|planned| st.files.get(file).is_some_and(|f| planned.contains(f)))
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
}

impl Job {
    fn run(self) -> (PathBuf, MoveResult) {
        let res = move_frames::move_to_folder(&self.chosen, &self.listed, &self.dest, self.apart);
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
    crate::panel::saves::finish(st, None);
    let n = frames.len();
    st.sheets.moving = Some(frames.iter().cloned().collect());
    app.set_status(tr!("moving {n} frame..." | "moving {n} frames..." % n).into());
    let job = Job {
        chosen: frames,
        listed: st.files.clone(),
        dest,
        apart: st.views.jpegs_apart,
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

/// Land a completed move on the window's thread: update the index,
/// stacks, and browser list, and report what happened on the status line.
pub(crate) fn land(st: &mut State, app: &App, worker: &Worker, dest: PathBuf, result: MoveResult) {
    st.sheets.moving = None;

    for (path, why) in &result.skipped {
        tracing::warn!("{} left where it is: {why}", file_name(path));
    }

    let shown_dest = dunce::simplified(&dest).display().to_string();
    let mut status = if result.moved.is_empty() {
        tr!("nothing moved")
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
    tracing::info!("move: {status}");

    if result.moved.is_empty() {
        app.set_status(status.into());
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
        .filter_map(|(from, to)| {
            st.files
                .iter()
                .position(|f| f == from)
                .map(|i| (i, to.clone()))
        })
        .collect();

    if matched.is_empty() {
        app.set_status(status.into());
        return;
    }

    if dest_in_view(st, &dest) {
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
            // Select A and B (cells 0 and 1), leave C (cell 2) unselected.
            st.current = Some(0);
            st.views.picked.push(0);
            st.views.picked.push(1);
            assert_eq!(drag_count(&st, 0), 2);
            assert_eq!(drag_count(&st, 2), 1);

            // Offline destination is refused without starting a move.
            st.views.library.offline.insert(dst.clone());
            drop_on_folder(&mut st, &app, &worker, 0, 0);
            assert!(st.sheets.moving.is_none());

            // Online destination moves the whole selection when dragging A.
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

            // Spring-loading root_b temporarily switches shown_for to root_b.
            assert!(crate::tree::shown_for(&st).is_none());
            crate::tree::spring_root(&mut st, &app, &root_b);
            assert_eq!(
                crate::tree::shown_for(&st),
                Some((root_b.as_path(), root_b.as_path()))
            );
            crate::tree::clear_spring_root(&mut st, &app);
            assert!(crate::tree::shown_for(&st).is_none());

            // Dropping directly onto root_b moves A and its sidecar there.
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
}
