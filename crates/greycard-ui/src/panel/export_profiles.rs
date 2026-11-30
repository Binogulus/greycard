//! The export sheet's color profiles loaded from files: the last few
//! loaded, offered again by their descriptions, and the button that
//! loads another from the desktop's chooser. A profile chosen is the
//! sheet's space by its path ([`crate::export::Output`]); one that is
//! not an RGB matrix profile is refused, said in a line, and its reason
//! goes to the log.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::export::{FileProfile, Output};
use crate::{App, STATE, Shared, State, settings, tr};

/// How many profiles loaded from files the sheet remembers.
pub(crate) const REMEMBERED: usize = 5;

/// The remembered profiles as the settings keep them, by path, with
/// any whose file is gone or no longer serves dropped, said in the log
/// only.
pub(crate) fn remembered(paths: &[String]) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for path in paths.iter().map(PathBuf::from) {
        if kept.contains(&path) || kept.len() == REMEMBERED {
            continue;
        }
        match FileProfile::load(&path) {
            Ok(_) => kept.push(path),
            Err(why) => tracing::info!(
                "the export profile {} is dropped from the list: {why}",
                path.display()
            ),
        }
    }
    kept
}

/// The rows the sheet shows: the remembered profiles, and before them
/// the sheet's own space when it is a file they do not hold (a preset's
/// chosen), by its description, or by its file's name when it does not
/// serve, so a chosen space is always on show.
pub(crate) fn show(st: &State, app: &App) {
    let current = app.get_export_space().to_string();
    let mut keys: Vec<PathBuf> = st.work.export_profiles.clone();
    if let Some(path) = crate::export::file_key(&current)
        && !keys.iter().any(|k| k == path)
    {
        keys.insert(0, path.to_path_buf());
    }
    let labels: Vec<slint::SharedString> = keys
        .iter()
        .map(|k| match Output::from_key(&k.to_string_lossy()) {
            Some(Output::File(p)) => p.description().into(),
            _ => k
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .into(),
        })
        .collect();
    let keys: Vec<slint::SharedString> = keys
        .iter()
        .map(|k| k.to_string_lossy().as_ref().into())
        .collect();
    app.set_export_profile_keys(ModelRc::new(VecModel::from(keys)));
    app.set_export_profile_labels(ModelRc::new(VecModel::from(labels)));
}

/// A file the chooser answered with: loaded and made the sheet's
/// space, first in the remembered list and kept in the settings file
/// at once, as a preset is; or refused, with the reason in the log.
/// A path the sheet could not name it by again (not whole, or not
/// UTF-8) is refused as well: it would load now and not at export.
pub(crate) fn chosen(st: &mut State, app: &App, path: &Path) {
    let loaded = match crate::export::key_of_file(path) {
        Some(_) => FileProfile::load(path),
        None => Err(crate::export::Refused::Unreadable(
            "its path is not one the settings can keep".into(),
        )),
    };
    match loaded {
        Ok(profile) => {
            tracing::info!(
                "export profile {} loaded: {}",
                path.display(),
                profile.description()
            );
            let list = &mut st.work.export_profiles;
            list.retain(|p| p != path);
            list.insert(0, path.to_path_buf());
            list.truncate(REMEMBERED);
            app.set_export_space(path.to_string_lossy().as_ref().into());
            show(st, app);
            if let Some(file) = &st.window.settings_file {
                let list = keys(&st.work.export_profiles);
                settings::Settings::change_at(file, |s| s.export_profiles = list);
            }
        }
        Err(why) => {
            tracing::warn!("export profile {} refused: {why}", path.display());
            let file = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.set_status(
                // A profile file the export cannot use
                tr!(
                    "not loaded: {file} is not a profile an export can use",
                    file = file
                )
                .into(),
            );
        }
    }
}

/// The remembered profiles taken from the settings at the start: each
/// file looked at on a thread of its own, since one on a mount that
/// stalls would hold the window, and the sheet's rows put up when all
/// are in. Until then the list is the file's as it stands, so a close
/// before the look keeps it, and one chosen meanwhile stays first.
pub(crate) fn remember_at_start(st: &mut State, app: &App, paths: Vec<String>) {
    let mut list: Vec<PathBuf> = Vec::new();
    for p in paths.iter().map(PathBuf::from) {
        if !list.contains(&p) && list.len() < REMEMBERED {
            list.push(p);
        }
    }
    st.work.export_profiles = list;
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let kept = remembered(&paths);
        let gone: Vec<PathBuf> = paths
            .iter()
            .map(PathBuf::from)
            .filter(|p| !kept.contains(p))
            .collect();
        let _ = weak.upgrade_in_event_loop(move |app| {
            let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                return;
            };
            let mut st = state.borrow_mut();
            st.work.export_profiles.retain(|p| !gone.contains(p));
            show(&st, &app);
        });
    });
}

/// The list as the settings file keeps it.
pub(crate) fn keys(list: &[PathBuf]) -> Vec<String> {
    list.iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// What the profile chooser answers in a test, in place of asking:
    /// `Some(file)`, or none (and when nothing is set) a cancel.
    pub(crate) static CHOSEN: std::cell::RefCell<Option<Option<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
    /// The folder the last chooser asked in a test opened on.
    pub(crate) static ASKED: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Ask the desktop for a profile, opening beside the last one loaded
/// or where the platform keeps profiles; `then` has the answer on the
/// window's thread. A test answers at once with [`CHOSEN`].
fn ask(app: &App, current: PathBuf, then: impl Fn(&App, PathBuf) + Send + 'static) {
    #[cfg(test)]
    {
        ASKED.with(|a| *a.borrow_mut() = Some(current));
        if let Some(file) = CHOSEN.with(|c| c.borrow_mut().take()).flatten() {
            then(app, file);
        }
    }
    #[cfg(not(test))]
    crate::panel::viewport::choose_icc(app, tr!("Color"), current, then);
}

pub(crate) fn install(app: &App, state: &Rc<Shared>) {
    let (state, app_weak) = (state.clone(), app.as_weak());
    app.on_export_profile_choose(move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        let current = state
            .borrow()
            .work
            .export_profiles
            .first()
            .cloned()
            .unwrap_or_default();
        ask(&app, current, |app, path| {
            let Some(state) = STATE.with(|s| s.borrow().clone()) else {
                return;
            };
            chosen(&mut state.borrow_mut(), app, &path);
        });
    });
}

#[cfg(test)]
mod tests;
