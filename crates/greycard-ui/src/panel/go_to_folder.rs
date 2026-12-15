//! The frame menu's Go to folder, Lightroom's Go to Folder in Library
//! and darktable's collect to folder: the frame right-clicked in a
//! collection, every root, a filter's result, a list of files from
//! several folders, or a folder with those under it, shown in its own
//! folder, chosen there and brought into view.
//!
//! The folder opens as its row in the tree opens it (`tree::view_for`,
//! the switch for the folders under it as the user left it), or, under
//! no root, as Open folder opens it. Either is read off the window's
//! thread, and lands as any open does: Recently opened and the back
//! and forward history take it, the tree unfolds to it and marks it,
//! the grid stays the grid and the loupe the loupe. A folder gone, or
//! a share not answering, is what that open says of it, and the list
//! is left as it was.
//!
//! Once the list lands, the frame asked for is chosen: its own cell, or
//! the version's for a virtual copy; a member a closed stack hides
//! opens its stack, as S would, so the frame asked for is the one on
//! screen. The filter is the folder's as for any open, except that one
//! hiding the frame is cleared, as it is for files opened by name: the
//! frame asked for is never left out of sight.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use slint::ComponentHandle;

use crate::panel::browser::{file_name, rebuild_browser, row_of};
use crate::panel::visited::{Place, place_of};
use crate::roots::View;
use crate::versions::Cell;
use crate::worker::Worker;
use crate::{App, FilterState, Shared, State, filter};

/// The frame a Go to folder asked for, chosen when the list it opened
/// lands; any later list asked for lets it go.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    generation: u64,
    path: PathBuf,
    version: Option<Arc<str>>,
}

/// Where Go to folder takes a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// A folder of a root's tree, opened as its row opens it.
    View(View),
    /// A folder under no root, opened from the disk.
    Disk(PathBuf),
}

/// The folder `path` is in, made absolute as the reveal makes it.
fn folder_of(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// Where cell `c`'s frame would be taken, and its folder.
fn target(st: &State, c: usize) -> Option<(Target, PathBuf)> {
    let dir = folder_of(st.path_at(c)?)?;
    let target = match st.views.library.roots.root_of(&dir) {
        Some(root) => Target::View(crate::tree::view_for(root, &dir, st.views.tree.subfolders)),
        None => Target::Disk(dir.clone()),
    };
    Some((target, dir))
}

/// Whether a view lists the folders under its folder too.
fn deep(view: &View) -> bool {
    matches!(view, View::Branch { deep: true, .. } | View::Roots(Some(_)))
}

/// Whether the menu offers Go to folder over cell `c`: not when its
/// folder is the place shown already, its own frames listed, or with
/// those under it as the switch would open it again.
pub(crate) fn offered(st: &State, c: usize) -> bool {
    let Some((target, dir)) = target(st, c) else {
        return false;
    };
    if place_of(st) != Some(Place::Folder(dir)) {
        return true;
    }
    match target {
        Target::View(view) => deep(&st.views.view) && view != st.views.view,
        Target::Disk(_) => false,
    }
}

/// Go to folder, over the frame the menu was opened on: its folder's
/// open sent off the window's thread, and the frame noted to choose
/// when it lands.
pub(crate) fn go(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) {
    let (target, path, version) = {
        let st = state.borrow();
        let Some(c) = st.views.menu_file.or(st.current) else {
            return;
        };
        if !offered(&st, c) {
            return;
        }
        let (Some((target, _)), Some(path), Some(cell)) =
            (target(&st, c), st.path_at(c), st.cell(c))
        else {
            return;
        };
        (target, path.clone(), cell.version.clone())
    };
    tracing::info!("go to folder: {} in {:?}", file_name(&path), target);
    let sent = match target {
        Target::View(view) => crate::roots::open_view_on(
            state,
            app,
            worker,
            view,
            crate::roots::On::Left(path.clone()),
        ),
        Target::Disk(dir) => {
            crate::panel::browser::open_folder_on(state, app, worker, &dir, Some(path.clone()));
            true
        }
    };
    if sent {
        let mut st = state.borrow_mut();
        st.views.go_to = Some(Asked {
            generation: st.views.view_generation,
            path,
            version,
        });
    }
}

/// A list landed whose file `select` is the one to open: when it is the
/// list a Go to folder asked for and has its frame, that frame's cell,
/// a closed stack hiding it opened first. Called with the cells made
/// and before the browser's rows are.
pub(crate) fn landing(st: &mut State, select: usize) -> Option<usize> {
    let asked = st.views.go_to.take()?;
    if asked.generation != st.views.view_generation {
        return None;
    }
    // The read matched the path to the list by its canonical folder; a
    // file of that name is the one it found.
    let file = st
        .files
        .get(select)
        .filter(|f| f.file_name() == asked.path.file_name())
        .map(|_| select)
        .or_else(|| st.files.iter().position(|f| *f == asked.path));
    let Some(file) = file else {
        tracing::info!(
            "go to folder: {} is not in the folder's list",
            asked.path.display()
        );
        return None;
    };
    let version = asked.version.as_deref();
    if let Some(c) = st.cell_of(file, version) {
        return Some(c);
    }
    let cell = Cell {
        file,
        version: asked.version.clone(),
    };
    let stack = st
        .views
        .stacks_listed
        .iter()
        .find(|l| !l.open && l.members.contains(&cell))
        .map(|l| l.id.clone());
    if let Some(id) = stack {
        tracing::info!("go to folder: its stack opened");
        st.views.stacks.set_open(&id, true);
        crate::versions::list(st);
    }
    st.cell_of(file, version)
}

/// The rows made for the list a Go to folder landed, `c` its frame:
/// a filter hiding it cleared, and the rows made again.
pub(crate) fn shown(st: &mut State, app: &App, c: usize) {
    if row_of(st, c).is_some() || st.views.filter.is_empty() {
        return;
    }
    tracing::info!("browser filter cleared for the frame gone to");
    st.views.filter = filter::Filter::default();
    app.global::<FilterState>().set_text("".into());
    rebuild_browser(st, app);
}

#[cfg(test)]
mod tests;
