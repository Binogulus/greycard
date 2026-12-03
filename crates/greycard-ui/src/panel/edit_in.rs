//! Edit in another editor, from the frame menu, as Lightroom hands a
//! frame to one: the frame exported with its edit as a 16-bit TIFF
//! beside its file, under its name and "-edit", through the export's
//! own path as a set of one; the file handed to the app picked from the
//! Settings sheet's list (`crate::edit_in` builds the command); and the file
//! watched, so that once the app has written it the index has it and
//! the list shows it beside its raw, stacked with it.
//!
//! The export is the sheet's defaults but for the format, TIFF 16-bit,
//! and the color space and the metadata, which are the sheet's: what
//! the last export went out with unless they have been changed since,
//! so a sheet set to None hands over a file with none. The name goes through
//! the set's naming, so a file there already is never written over.
//! The frame right-clicked is the one exported, a version as itself.
//!
//! An app that takes the raw (`how::Takes::Raw`: PureRAW, Photo AI) is
//! handed the raw itself, with no export: offered for a camera raw, a
//! mosaic, and greyed for a picture or a linear DNG such a tool or a
//! merge wrote. The hand-over takes a list of frames and splits it
//! into as many launches as the command line needs (`how::launches`),
//! and each frame's History notes the app it went to.
//!
//! The watch is one thread over every file handed over, looking at
//! each file's time and size once a second, off the window's thread
//! since the folder may be a share that stops answering. A save is
//! taken once its stamp has held across two looks, so a writer still
//! at work is waited for; the file is hashed then, and its raw once,
//! at its first look, as is the file as the export left it. A save
//! lets go of what the window holds under the content before it, so
//! the save shows. A file is let go once it has been gone for a
//! while, or a while after its last save was taken, and every file is
//! let go with the window.

#[cfg(test)]
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use greycard_library::collections::Reference;
use slint::ComponentHandle;

use crate::edit_in::{self as how, EditInApp, Platform, Stamp, Takes};
use crate::export::{Format, OnExists};
use crate::sheet::Sheet;
use crate::worker::Worker;
use crate::{App, Shared, State, chooser, queue, tr};

/// How often a watched file is looked at.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// How many looks in a row a file may be gone before it is let go. A
/// look counts only when the file's folder answers, so a share that
/// has dropped out keeps its watches.
const GONE_LOOKS: u32 = 60;
/// How many times a raw that will not read is tried for its hash.
const RAW_TRIES: u8 = 3;

/// How long after its last save was taken a file is let go.
const KEEP_AFTER: Duration = Duration::from_secs(60 * 60);

/// What goes after the frame's name.
pub(crate) const SUFFIX: &str = "-edit";

/// Edit in as the window holds it.
#[derive(Default)]
pub(crate) struct EditIn {
    /// The apps added on the Settings sheet, in the order added, each
    /// with its name, worked out as it is added or read; none offers
    /// no Edit in.
    pub(crate) apps: Vec<Listed>,
    /// Those of them the frame menu offers, by place: the ones on the
    /// disk when it was last built, a raw app only for a camera raw.
    offered: Vec<Offered>,
    /// Whether the frame the menu was last built for is a camera raw,
    /// as far as the session knows without reading it: what decides
    /// whether a raw app is offered.
    raw_frame: bool,
    /// The set exporting a frame for an app, until its frame is done,
    /// and that frame: its file, its version's id, and the app.
    set: Option<Arc<queue::Set>>,
    frame: Option<(PathBuf, Option<String>, PathBuf)>,
    /// The arguments that app is launched with, taken with it at the
    /// press, so a list changed meanwhile never changes them.
    frame_args: Vec<String>,
    /// The files handed to the app, one a name, shared with the
    /// thread that watches them; it lets go when this does.
    pub(crate) watches: Arc<Mutex<Vec<Watch>>>,
    /// A name or arguments typed and not yet written.
    typed: bool,
    /// Whether that thread is running.
    watching: bool,
    /// A file the app wrote was given to the indexer: the list is read
    /// again once its row is in.
    relist: bool,
}

/// An app on the Settings sheet's list: its path, the name worked out
/// for it, what it is handed, the name and the arguments the user gave
/// it, none for none, and what the settings say of it that this build
/// does not know (`how::EditInApp::other`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Listed {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) takes: Takes,
    pub(crate) label: Option<String>,
    pub(crate) args: Option<String>,
    pub(crate) other: serde_json::Map<String, serde_json::Value>,
}

impl Listed {
    /// The name it goes by in the menu, the status line, and History:
    /// the user's, else the one worked out.
    pub(crate) fn shown(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
}

/// An app the frame menu offers: its path, the name it goes by, what it
/// is handed, and its arguments in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offered {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) takes: Takes,
    pub(crate) args: Vec<String>,
}

/// A file handed to the app.
pub(crate) struct Watch {
    /// The watch's own number, so a look that read the disk for one
    /// never lands on another handed over under its name meanwhile.
    id: u64,
    pub(crate) out: PathBuf,
    /// The file it was exported from, as the list names it, and the
    /// version, none for the file's own.
    pub(crate) source: PathBuf,
    pub(crate) version: Option<String>,
    /// The raw's hash, read at the file's first look.
    raw_hash: Option<String>,
    /// How many looks have tried to read the raw.
    raw_tries: u8,
    /// The key the window's pictures of the file are kept under, its
    /// content hash and its stamp (`worker::thumb_key`): the export's,
    /// read at the first look while the file is still as written, then
    /// each save's. What a save lets go of.
    held: Option<(String, u64)>,
    /// Whether the first look has tried for the export's key.
    held_tried: bool,
    settle: how::Settle,
    /// How many looks in a row the file has been gone.
    gone: u32,
    /// When its last save was taken.
    taken: Option<Instant>,
}

/// A save of a watched file taken: the file, what it was exported
/// from, its hash and its raw's, and the key the window's pictures of
/// it were kept under before the save.
pub(crate) struct Changed {
    pub(crate) out: PathBuf,
    pub(crate) source: PathBuf,
    pub(crate) version: Option<String>,
    pub(crate) raw_hash: Option<String>,
    pub(crate) edit_hash: Option<String>,
    pub(crate) was: Option<(String, u64)>,
}

/// `path`'s content hash, none (and said) when it will not read.
fn hash(path: &Path) -> Option<String> {
    greycard_library::hash_file(path)
        .map_err(|e| tracing::warn!("edit in: {}: {e}", path.display()))
        .ok()
}

/// What a file's pictures are kept under: its content hash and its
/// stamp (`worker::thumb_key`).
type ThumbKey = (String, u64);

/// One watched file as a look found it: the watch, the file, its stamp
/// (none when the file is gone, unknown when its folder does not
/// answer, as on a share that dropped out), the raw's hash when the
/// look read it, and the export's key when the look tried for it.
type Seen = (
    u64,
    PathBuf,
    Option<Option<Stamp>>,
    Option<Option<String>>,
    Option<Option<(String, u64)>>,
);

/// What a look asks of one watched file: the watch, the file, its
/// source, whether to hash the raw, and the stamp the export left when
/// the export's key is still to be read.
type Asked = (u64, PathBuf, PathBuf, bool, Option<Option<Stamp>>);

/// The key of `out` (`worker::thumb_key`) while it is still as the
/// export left it, `handed`: none once the app has written it, which a
/// stamp before and after the read tells.
fn export_key(out: &Path, handed: Option<Stamp>) -> Option<(String, u64)> {
    let handed = handed?;
    if how::stamp_of(out) != Some(handed) {
        return None;
    }
    let key = crate::worker::thumb_key(out)?;
    (how::stamp_of(out) == Some(handed)).then_some(key)
}

/// One look at every watched file: the saves that have settled, each
/// hashed, and the files gone too long or kept long enough let go. The
/// disk is asked with the list let go, so a share that is slow to
/// answer never holds the window's thread at the lock.
pub(crate) fn look(watches: &Mutex<Vec<Watch>>) -> Vec<Changed> {
    let asked: Vec<Asked> = watches
        .lock()
        .expect("edit in watches")
        .iter()
        .map(|w| {
            let raw = w.raw_hash.is_none() && w.raw_tries < RAW_TRIES;
            let export = (!w.held_tried && w.taken.is_none()).then(|| w.settle.taken());
            (w.id, w.out.clone(), w.source.clone(), raw, export)
        })
        .collect();
    let seen: Vec<Seen> = asked
        .into_iter()
        .map(|(id, out, source, raw, export)| {
            let raw = raw.then(|| hash(&source));
            let export = export.map(|handed| export_key(&out, handed));
            let stamp = match how::stamp_of(&out) {
                Some(stamp) => Some(Some(stamp)),
                None => out.parent().is_none_or(|p| p.is_dir()).then_some(None),
            };
            (id, out, stamp, raw, export)
        })
        .collect();
    let mut taken = Vec::new();
    {
        let mut list = watches.lock().expect("edit in watches");
        for (id, out, stamp, raw, export) in seen {
            // Let go, or handed over again, meanwhile.
            let Some(w) = list.iter_mut().find(|w| w.id == id) else {
                continue;
            };
            if let Some(raw) = raw {
                w.raw_tries += 1;
                w.raw_hash = raw;
            }
            if let Some(export) = export {
                w.held_tried = true;
                w.held = w.held.take().or(export);
            }
            let Some(stamp) = stamp else {
                continue;
            };
            w.gone = if stamp.is_none() { w.gone + 1 } else { 0 };
            if w.settle.look(stamp) {
                w.taken = Some(Instant::now());
                taken.push((
                    id,
                    out,
                    w.source.clone(),
                    w.version.clone(),
                    w.raw_hash.clone(),
                    w.held.clone(),
                ));
            }
        }
        list.retain(|w| {
            let keep = w.gone < GONE_LOOKS && w.taken.is_none_or(|t| t.elapsed() < KEEP_AFTER);
            if !keep {
                tracing::info!("edit in: {} no longer watched", w.out.display());
            }
            keep
        });
    }
    let taken: Vec<(u64, Changed, Option<ThumbKey>)> = taken
        .into_iter()
        .map(|(id, out, source, version, raw_hash, was)| {
            let key = crate::worker::thumb_key(&out);
            if key.is_none() {
                tracing::warn!("edit in: {}: not hashed", out.display());
            }
            let changed = Changed {
                edit_hash: key.as_ref().map(|(h, _)| h.clone()),
                out,
                source,
                version,
                raw_hash,
                was,
            };
            (id, changed, key)
        })
        .collect();
    // Each save's key is what the next lets go of.
    let mut list = watches.lock().expect("edit in watches");
    for (id, _, key) in &taken {
        if let Some(w) = list.iter_mut().find(|w| w.id == *id) {
            w.held = key.clone();
        }
    }
    drop(list);
    taken.into_iter().map(|(_, c, _)| c).collect()
}

/// The name `path` is shown by: a desktop entry's own when it reads.
fn name_of(path: &Path) -> String {
    let entry = how::is_desktop_entry(path)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten();
    how::app_name(path, entry.as_deref())
}

/// The apps `apps`, in order, each named once here: the Settings
/// sheet's list, and the frame menu's offer.
pub(crate) fn set_apps(app: &App, edit_in: &mut EditIn, apps: Vec<EditInApp>) {
    edit_in.apps = apps
        .into_iter()
        .map(|a| {
            let path = PathBuf::from(a.path);
            Listed {
                name: name_of(&path),
                path,
                takes: a.takes,
                label: a.name,
                args: a.args,
                other: a.other,
            }
        })
        .collect();
    show_list(app, edit_in);
    offer(app, edit_in);
}

/// The Settings sheet's list: every app by the name worked out for it,
/// the name and the arguments the user gave it, whether it takes the
/// raw, and whether it can take arguments (a desktop entry cannot).
fn show_list(app: &App, edit_in: &EditIn) {
    // Row by row where the list is as long as it was, so a field the
    // user is in is not made anew under the hand.
    fn put<T: Clone + PartialEq + 'static>(
        was: slint::ModelRc<T>,
        now: Vec<T>,
    ) -> slint::ModelRc<T> {
        use slint::Model;
        if was.row_count() != now.len() || now.is_empty() {
            return Rc::new(slint::VecModel::from(now)).into();
        }
        for (i, v) in now.into_iter().enumerate() {
            if was.row_data(i).as_ref() != Some(&v) {
                was.set_row_data(i, v);
            }
        }
        was
    }
    let text = |was: slint::ModelRc<slint::SharedString>, f: &dyn Fn(&Listed) -> &str| {
        put(was, edit_in.apps.iter().map(|a| f(a).into()).collect())
    };
    let flag = |was: slint::ModelRc<bool>, f: &dyn Fn(&Listed) -> bool| {
        put(was, edit_in.apps.iter().map(f).collect())
    };
    app.set_edit_in_list(text(app.get_edit_in_list(), &|a| a.name.as_str()));
    app.set_edit_in_labels(text(app.get_edit_in_labels(), &|a| {
        a.label.as_deref().unwrap_or("")
    }));
    app.set_edit_in_args(text(app.get_edit_in_args(), &|a| {
        a.args.as_deref().unwrap_or("")
    }));
    app.set_edit_in_raw(flag(app.get_edit_in_raw(), &|a| a.takes == Takes::Raw));
    app.set_edit_in_entry(flag(app.get_edit_in_entry(), &|a| {
        how::is_desktop_entry(&a.path)
    }));
}

/// The frame menu's apps, as it is built: only those still on the
/// disk, so a stale one is never offered but stays on the list until
/// it is taken off. A raw app is greyed unless the menu's frame is a
/// camera raw, never left out: the menu keeps one shape whatever the
/// frame (an item of its own for one app, a submenu for more), which a
/// menu that turned from a submenu into an item between two frames did
/// not. A stat an app; the names were worked out before.
pub(crate) fn offer(app: &App, edit_in: &mut EditIn) {
    let raw_frame = edit_in.raw_frame;
    edit_in.offered = edit_in
        .apps
        .iter()
        .filter(|a| a.path.exists())
        .map(|a| Offered {
            path: a.path.clone(),
            name: a.shown().to_string(),
            takes: a.takes,
            args: a.args.as_deref().map(how::split_args).unwrap_or_default(),
        })
        .collect();
    let names: Vec<slint::SharedString> = edit_in
        .offered
        .iter()
        .map(|o| o.name.as_str().into())
        .collect();
    let enabled: Vec<bool> = edit_in
        .offered
        .iter()
        .map(|o| o.takes == Takes::Tiff || raw_frame)
        .collect();
    app.set_edit_in_apps(Rc::new(slint::VecModel::from(names)).into());
    let sends: Vec<bool> = edit_in
        .offered
        .iter()
        .map(|o| o.takes == Takes::Raw)
        .collect();
    app.set_edit_in_enabled(Rc::new(slint::VecModel::from(enabled)).into());
    app.set_edit_in_any_sends(sends.contains(&true));
    app.set_edit_in_sends(Rc::new(slint::VecModel::from(sends)).into());
}

/// The frame menu is built for cell `c`: whether its raw apps are
/// offered or greyed. A camera raw only ([`camera_raw`]), by what the
/// session knows without a read, so the menu never waits on the disk; a
/// raw whose mosaic is not known yet is offered, and read at the press,
/// off the window's thread.
pub(crate) fn menu_for(st: &mut State, c: Option<usize>) {
    let raw = c.is_some_and(|c| {
        st.path_at(c).is_some_and(|p| camera_raw_name(p))
            && !matches!(
                crate::panel::browser::known_mosaic(st, c),
                crate::panel::browser::OpenMosaic::NotMosaic
                    | crate::panel::browser::OpenMosaic::Unreadable
            )
    });
    st.work.edit_in.raw_frame = raw;
}

/// Whether `path` is named as a camera raw can be: a raw's extension,
/// and not a name greycard writes (`.greycard` before the extension).
/// A DNG may still be linear ([`camera_raw`] reads it to know).
fn camera_raw_name(path: &Path) -> bool {
    greycard_core::decode::is_raw_path(path)
        && !path.file_stem().is_some_and(|s| {
            s.to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".greycard")
        })
}

/// Whether `path` is a camera raw, a mosaic a raw-first tool develops:
/// [`camera_raw_name`], and a mosaic by what the session knows, which
/// the hand-over has had read where it was not known ([`raws_unread`]).
/// A linear DNG (a merge's, or a raw tool's own result) and a raw that
/// will not read are not. Nor is a monochrome sensor, since the decoder
/// finds no CFA in one (a Leica Monochrom's DNG is linear raw, one
/// sample a pixel) and calls it no mosaic; but a CFA no demosaic of
/// ours takes ([`greycard_core::raw::Mosaic::Other`]) is a camera raw.
fn camera_raw(st: &State, path: &Path) -> bool {
    use crate::panel::browser::{OpenMosaic, known_mosaic_of};
    camera_raw_name(path) && matches!(known_mosaic_of(st, path), OpenMosaic::Known(_))
}

/// The files of `frames` whose mosaic is still to be read, each once.
fn raws_unread(st: &State, frames: &[usize]) -> Vec<crate::rows::Wanted> {
    use crate::panel::browser::{OpenMosaic, known_mosaic_of};
    let mut paths: Vec<&PathBuf> = Vec::new();
    for p in frames.iter().filter_map(|&c| st.path_at(c)) {
        if camera_raw_name(p)
            && known_mosaic_of(st, p) == OpenMosaic::Unknown
            && !paths.contains(&p)
        {
            paths.push(p);
        }
    }
    paths
        .into_iter()
        .map(|p| crate::rows::Wanted::Mosaic(p.clone()))
        .collect()
}

/// The export Edit in writes: the sheet's defaults as TIFF 16-bit, in
/// the color space and with the metadata the sheet holds. A grey space
/// is sRGB here: what the app saves is read back, and a picture's grey
/// profile is not (`greycard_core::picture`).
pub(crate) fn settings_for(app: &App) -> crate::export::Settings {
    let mut settings = Sheet {
        format: Format::Tiff.name().into(),
        space: app.get_export_space().into(),
        metadata: app.get_export_metadata().into(),
        ..Sheet::default()
    }
    .settings();
    settings.space = settings.space.in_color();
    settings
}

/// The stem the file is written under: its source's and "-edit"; a
/// version's name joins it as for any export of a version.
pub(crate) fn stem_of(source: &Path) -> String {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    format!("{stem}{SUFFIX}")
}

/// Where the export of `source` (a version named `version`) goes, as
/// the set names it: beside the file, under [`stem_of`].
pub(crate) fn out_of(source: &Path, version: Option<&str>) -> PathBuf {
    queue::named_as(
        &[(source.to_path_buf(), version.map(str::to_string))],
        &[stem_of(source)],
        None,
        None,
        Format::Tiff,
        OnExists::Increment,
    )
    .into_iter()
    .next()
    .map(|(p, _)| p)
    .unwrap_or_default()
}

/// The frame menu's Edit in with the app at `which` of those it
/// offers: the frame right-clicked exported, once its sidecar is in
/// hand, or, for an app that takes the raw, the raw handed over.
pub(crate) fn asked(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, which: usize) {
    let (key, chosen, what) = {
        let mut held = state.borrow_mut();
        let st: &mut State = &mut held;
        let Some(chosen) = st.work.edit_in.offered.get(which).cloned() else {
            return;
        };
        // Gone since the menu was built: nothing written for it, and the
        // menu offers it no more.
        if !chosen.path.exists() {
            tracing::warn!(
                "edit in: {} is not there; nothing handed over",
                chosen.path.display()
            );
            offer(app, &mut st.work.edit_in);
            return;
        }
        // A raw hand-over exports nothing, so an export under way does
        // not hold it.
        if chosen.takes == Takes::Tiff && (st.work.exporting.is_some() || st.work.export_choosing) {
            app.set_status(tr!("not exported: another export is under way").into());
            return;
        }
        let Some(key) = st.views.menu_file.or(st.current).and_then(|c| st.key_of(c)) else {
            return;
        };
        // A request dropped or a frame gone says what was asked: an
        // export, or a raw that was not sent.
        let what = match chosen.takes {
            Takes::Tiff => crate::rows::Request::Export,
            Takes::Raw => crate::rows::Request::Send(chosen.name.clone()),
        };
        (key, chosen, what)
    };
    crate::rows::request(
        state,
        app,
        worker,
        vec![key.clone()],
        crate::rows::Scope::Line,
        what.clone(),
        Box::new(move |state, app, worker, at| {
            let frames: Vec<usize> = at.into_iter().flatten().collect();
            match chosen.takes {
                Takes::Tiff => start(state, app, &key, &frames, chosen),
                Takes::Raw => {
                    let (unread, keys) = {
                        let st = state.borrow();
                        let keys = frames.iter().filter_map(|&c| st.key_of(c)).collect();
                        (raws_unread(&st, &frames), keys)
                    };
                    crate::rows::after_mosaics(
                        state,
                        app,
                        worker,
                        unread,
                        keys,
                        crate::rows::Scope::Line,
                        what,
                        Box::new(move |state, app, _, at| {
                            let frames: Vec<usize> = at.into_iter().flatten().collect();
                            hand_raws(state, app, &key, &frames, &chosen);
                        }),
                    );
                }
            }
        }),
    );
}

/// The raws of `frames` (the one `pressed` today; a set later) handed to
/// `chosen`, by the name it goes by and with its arguments, with no export: each
/// frame's edit made a state as for an export, the hand-over noted in
/// its History, and every raw on as few command lines as hold them. A
/// frame that is not a camera raw ([`camera_raw`]) is left out, said
/// on the status line. A refusal at the press says the raw was not
/// sent, not that nothing was exported. When a launch past the first
/// will not start, the frames the launches before it carried are noted
/// and the rest are not, and the status line says how many went.
fn hand_raws(
    state: &Rc<Shared>,
    app: &App,
    pressed: &crate::versions::Key,
    frames: &[usize],
    chosen: &Offered,
) {
    let name = chosen.name.as_str();
    let one = 1;
    let not_sent = tr!("it was not sent" | "they were not sent" % one);
    let Some((_, _, frames, _)) =
        crate::panel::deliver::pressed_frames_as(state, app, pressed, frames, &not_sent)
    else {
        return;
    };
    let st = state.borrow();
    let mut handed: Vec<PathBuf> = Vec::new();
    let mut sent: Vec<(&PathBuf, &greycard_edit::Edit, Option<&str>)> = Vec::new();
    let mut left_out = 0usize;
    for (source, edit, _, _, version) in &frames {
        if !camera_raw(&st, source) {
            tracing::info!(
                "edit in: {} is not a camera raw; not handed over",
                source.display()
            );
            left_out += 1;
            continue;
        }
        sent.push((source, edit, version.as_ref().map(|v| v.id.as_str())));
        // A raw is handed once, whatever versions of it the set holds.
        if !handed.contains(source) {
            handed.push(source.clone());
        }
    }
    drop(st);
    if handed.is_empty() {
        if left_out > 0 {
            app.set_status(tr!("not sent: {app} takes a camera raw", app = name).into());
        }
        return;
    }
    let files: Vec<&Path> = handed.iter().map(PathBuf::as_path).collect();
    let (started, failed) = match hand_over_all(&chosen.path, &chosen.args, &files) {
        Ok(()) => (handed.len(), None),
        Err((started, e)) => (started, Some(e)),
    };
    // Noted once its launch has started, never for one that did not.
    let went = &handed[..started];
    {
        let mut st = state.borrow_mut();
        for (source, edit, version) in sent {
            if went.contains(source) {
                crate::panel::history::record_handed(&mut st, app, source, edit, version, name);
            }
        }
    }
    let n = started;
    match failed {
        None => {
            tracing::info!("edit in: {n} raw(s) handed to {}", chosen.path.display());
            app.set_status(
                tr!(
                    "{n} raw sent to {app}" | "{n} raws sent to {app}" % n,
                    app = name
                )
                .into(),
            );
        }
        Some(e) => {
            tracing::warn!(
                "edit in: {} would not start after {n} of {} raw(s): {e}",
                chosen.path.display(),
                handed.len()
            );
            let said = if n == 0 {
                tr!("{app} would not start", app = name)
            } else {
                tr!(
                    "{n} raw sent to {app}; it would not start for the rest"
                        | "{n} raws sent to {app}; it would not start for the rest" % n,
                    app = name
                )
            };
            app.set_status(said.into());
        }
    }
}

/// The export of the frame `pressed` for `chosen`, its sidecar in hand.
fn start(
    state: &Rc<Shared>,
    app: &App,
    pressed: &crate::versions::Key,
    frames: &[usize],
    chosen: Offered,
) {
    {
        let st = state.borrow();
        if st.work.exporting.is_some() || st.work.export_choosing {
            return;
        }
    }
    let Some((_, _, frames, _)) =
        crate::panel::deliver::pressed_frames(state, app, pressed, frames)
    else {
        return;
    };
    let Some(frame) = frames.into_iter().next() else {
        return;
    };
    let settings = settings_for(app);
    // A profile file the sheet names that does not serve: said, and
    // nothing handed over in another space.
    if let Err(e) = settings.space.check() {
        tracing::warn!("{e:#}");
        app.set_status(tr!("not exported: {why}", why = format!("{e:#}")).into());
        return;
    }
    let mut st = state.borrow_mut();
    let source = frame.0.clone();
    let version = frame.4.clone();
    let out = out_of(&source, version.as_ref().map(|v| v.name.as_str()));
    tracing::info!("edit in: {} to {}", source.display(), out.display());
    let set = crate::panel::deliver::start_set(
        &mut st,
        app,
        crate::panel::deliver::Pending {
            frames: vec![frame],
            folder: None,
            sub: None,
            settings,
            preset: None,
            stems: vec![stem_of(&source)],
        },
        OnExists::Increment,
    );
    st.work.edit_in.frame = set
        .is_some()
        .then(|| (source, version.map(|v| v.id), chosen.path));
    st.work.edit_in.frame_args = chosen.args;
    st.work.edit_in.set = set;
}

/// A frame of `set` done: when it is Edit in's and was written, the
/// file is handed to the app and watched.
pub(crate) fn frame_done(st: &mut State, app: &App, set: &Arc<queue::Set>, done: &queue::Done) {
    let edit_in = &mut st.work.edit_in;
    if !edit_in.set.as_ref().is_some_and(|s| Arc::ptr_eq(s, set)) {
        return;
    }
    edit_in.set = None;
    let (Some((source, version, chosen)), queue::Done::Exported { path, .. }) =
        (edit_in.frame.take(), done)
    else {
        return;
    };
    {
        // One watch a name: an earlier one's stamp would take this
        // export for a save.
        let mut list = edit_in.watches.lock().expect("edit in watches");
        list.retain(|w| w.out != *path);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        list.push(Watch {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            out: path.clone(),
            source,
            version,
            raw_hash: None,
            raw_tries: 0,
            held: None,
            held_tried: false,
            settle: how::Settle::from(how::stamp_of(path)),
            gone: 0,
            taken: None,
        });
    }
    if !std::mem::replace(&mut edit_in.watching, true) {
        watch(app, Arc::downgrade(&edit_in.watches));
    }
    let args = std::mem::take(&mut edit_in.frame_args);
    match hand_over(&chosen, &args, path) {
        Ok(()) => tracing::info!("edit in: {} handed to {}", path.display(), chosen.display()),
        Err(e) => tracing::warn!(
            "edit in: {} would not start for {}: {e}",
            chosen.display(),
            path.display()
        ),
    }
}

#[cfg(test)]
thread_local! {
    /// The commands a test's Edit in would have started.
    pub(crate) static LAUNCHED: RefCell<Vec<how::Launch>> = const { RefCell::new(Vec::new()) };
    /// The launch of a hand-over, counted from 0, at which a test's raw
    /// app will not start (none: every launch starts).
    pub(crate) static WONT_START: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// `file` opened in `chosen` with its arguments `args`, without waiting
/// on it. A desktop entry with no `gio` to launch it opens the file in
/// the desktop's own app for it instead.
fn hand_over(chosen: &Path, args: &[String], file: &Path) -> std::io::Result<()> {
    let launch = how::launch_with(chosen, args, file, Platform::this());
    #[cfg(test)]
    {
        LAUNCHED.with(|l| l.borrow_mut().push(launch));
        Ok(())
    }
    #[cfg(not(test))]
    match spawn(&launch) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && how::is_desktop_entry(chosen) => {
            tracing::warn!(
                "edit in: no {} to launch {}; the file opened with xdg-open",
                launch.program.display(),
                chosen.display()
            );
            spawn(&how::fallback(file))
        }
        other => other,
    }
}

/// `files` opened in `chosen`, as few launches as hold them
/// (`how::runs_with`), without waiting on any. No fallback for a desktop
/// entry with no `gio`: the desktop's own app for a raw is not the tool
/// chosen, so the hand-over fails and says so. The first launch that
/// will not start stops the rest, and says how many of `files` the
/// launches before it carried, the first so many.
fn hand_over_all(
    chosen: &Path,
    args: &[String],
    files: &[&Path],
) -> Result<(), (usize, std::io::Error)> {
    let mut started = 0;
    #[cfg(test)]
    let before = LAUNCHED.with(|l| l.borrow().len());
    for (launch, carries) in how::runs_with(chosen, args, files, Platform::this()) {
        #[cfg(test)]
        {
            let at = LAUNCHED.with(|l| l.borrow().len()) - before;
            if WONT_START.with(|w| w.get()) == Some(at) {
                return Err((started, std::io::ErrorKind::NotFound.into()));
            }
            LAUNCHED.with(|l| l.borrow_mut().push(launch));
        }
        #[cfg(not(test))]
        spawn(&launch).map_err(|e| (started, e))?;
        started += carries;
    }
    Ok(())
}

/// `launch` started and reaped on a thread of its own, so it is never
/// left a zombie and the window never waits on it.
#[cfg(not(test))]
fn spawn(launch: &how::Launch) -> std::io::Result<()> {
    let mut cmd = launch.command();
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    let mut child = crate::adapter::scrub(&mut cmd).spawn()?;
    let program = launch.program.clone();
    std::thread::spawn(move || match child.wait() {
        Ok(status) if !status.success() => {
            tracing::warn!("edit in: {} said {status}", program.display());
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("edit in: {}: {e}", program.display()),
    });
    Ok(())
}

/// The watched files looked at once a tick on a thread of its own
/// while the list is held, each save taken brought to the window's
/// thread.
fn watch(app: &App, watches: std::sync::Weak<Mutex<Vec<Watch>>>) {
    if cfg!(test) {
        return;
    }
    let weak = app.as_weak();
    let spawned = std::thread::Builder::new()
        .name("greycard edit in".into())
        .spawn(move || {
            loop {
                std::thread::sleep(WATCH_EVERY);
                let Some(list) = watches.upgrade() else {
                    return;
                };
                let taken = look(&list);
                drop(list);
                for c in taken {
                    let sent = weak.upgrade_in_event_loop(move |app| {
                        let (Some(state), Some(worker)) = (
                            crate::STATE.with(|s| s.borrow().clone()),
                            crate::WORKER.with(|w| w.borrow().clone()),
                        ) else {
                            return;
                        };
                        changed(&state, &app, &worker, c);
                    });
                    if sent.is_err() {
                        return;
                    }
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("edit in: the watch would not start: {e}");
    }
}

/// A watched file written by the app: given to the indexer, what the
/// window held of it before the save let go and asked for again, the
/// frame read again when it is the one open (`edited::file_rewritten`:
/// the file is listed as soon as greycard writes it under a watched
/// root, so even the app's first save is a rewrite), stacked with its
/// raw (after it in the raw's stack, or in a new stack of the two) and
/// the stack opened, and the list read again so it shows.
pub(crate) fn changed(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>, c: Changed) {
    {
        let mut held = state.borrow_mut();
        let st: &mut State = &mut held;
        let (source, version) = (c.source, c.version);
        tracing::info!("edit in: {} written", c.out.display());
        if let Some(index) = &st.views.index {
            index.file(c.out.clone());
            st.work.edit_in.relist = true;
        }
        crate::edited::file_rewritten(
            st,
            app,
            worker,
            &c.out,
            c.was.as_ref(),
            // A save before the first look leaves the export's key
            // unread: a hash that moved misses what was kept under the
            // old one, and one that did not (a change past the hashed
            // head at the same length) is the old one.
            c.edit_hash.as_deref(),
            c.edit_hash.as_deref(),
        );
        match (c.raw_hash, c.edit_hash) {
            (Some(raw_hash), Some(edit_hash)) => {
                let with = Reference {
                    hash: raw_hash,
                    hint: match st.file_by_path(&source) {
                        Some(f) => crate::stacks::hint_of_file(st, f)
                            .unwrap_or_else(|| crate::stacks::hint_of_path(st, &source)),
                        None => crate::stacks::hint_of_path(st, &source),
                    },
                    version,
                };
                let adding = Reference {
                    hash: edit_hash,
                    hint: crate::stacks::hint_of_path(st, &c.out),
                    version: None,
                };
                if st.views.stacks.stack_beside(with, adding).is_some() {
                    tracing::info!(
                        "edit in: {} stacked with {}",
                        c.out.display(),
                        source.display()
                    );
                    crate::panel::stacks::settle(st, app, worker);
                }
            }
            _ => tracing::warn!("edit in: {} not stacked: unread", c.out.display()),
        }
    }
    crate::roots::refresh_view(state, app, worker);
}

/// The indexer has written rows: a file the app wrote among them is
/// listed now.
pub(crate) fn indexed(state: &Rc<Shared>, app: &App) {
    let relist = std::mem::take(&mut state.borrow_mut().work.edit_in.relist);
    if relist && let Some(worker) = crate::WORKER.with(|w| w.borrow().clone()) {
        crate::roots::refresh_view(state, app, &worker);
    }
}

#[cfg(test)]
thread_local! {
    /// What the app's chooser answers in a test, in place of asking.
    pub(crate) static CHOSEN_IN_TEST: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The Settings sheet's Edit in list's Add...: an app asked of the
/// desktop's file chooser, opening where the last one added is or
/// where the platform keeps its apps, and added when one is picked.
fn choose(state: &Rc<Shared>, app: &App) {
    let start = state
        .borrow()
        .work
        .edit_in
        .apps
        .last()
        .map(|a| a.path.as_path())
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| how::apps_folder(Platform::this()));
    #[cfg(test)]
    {
        let _ = start;
        let answer = CHOSEN_IN_TEST.with(|c| c.borrow_mut().take());
        chosen(state, app, Ok(answer));
    }
    #[cfg(not(test))]
    {
        let weak = app.as_weak();
        chooser::choose_open(
            tr!("Edit in"),
            start,
            (String::new(), Vec::new()),
            move |picked| {
                let _ = weak.upgrade_in_event_loop(move |app| {
                    if let Some(state) = crate::STATE.with(|s| s.borrow().clone()) {
                        chosen(&state, &app, picked);
                    }
                });
            },
        );
    }
}

/// The apps as the list now holds them: shown, and written to the
/// settings.
fn kept(st: &mut State, app: &App) {
    st.work.edit_in.typed = false;
    show_list(app, &st.work.edit_in);
    offer(app, &mut st.work.edit_in);
    let kept: Vec<EditInApp> = st
        .work
        .edit_in
        .apps
        .iter()
        .map(|a| EditInApp {
            path: a.path.to_string_lossy().into_owned(),
            takes: a.takes,
            name: a.label.clone(),
            args: a.args.clone(),
            other: a.other.clone(),
        })
        .collect();
    crate::panel::crop::keep_in_file(st, |s| s.edit_in = kept);
}

/// The chooser's answer: an app added at the list's end, shown, and
/// written to the settings; one on the list already stays where it is;
/// a cancel leaves the list as it was.
fn chosen(state: &Rc<Shared>, app: &App, picked: anyhow::Result<Option<PathBuf>>) {
    match picked {
        Ok(Some(path)) => {
            let mut st = state.borrow_mut();
            if st
                .work
                .edit_in
                .apps
                .iter()
                .any(|a| how::same_app(&a.path, &path))
            {
                return;
            }
            tracing::info!("edit in: {} added", path.display());
            let name = name_of(&path);
            st.work.edit_in.apps.push(Listed {
                path,
                name,
                ..Listed::default()
            });
            kept(&mut st, app);
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!("file chooser: {e:#}");
            app.set_settings_note(chooser::chooser_failed(&e).into());
        }
    }
}

/// The list's × on the app at `at`: taken off, shown, and written.
fn remove(state: &Rc<Shared>, app: &App, at: usize) {
    let mut st = state.borrow_mut();
    if at >= st.work.edit_in.apps.len() {
        return;
    }
    let gone = st.work.edit_in.apps.remove(at);
    tracing::info!("edit in: {} taken off", gone.path.display());
    kept(&mut st, app);
}

/// The list's choice of what the app at `at` is handed, by its word
/// (`tiff` or `raw`): kept, shown, and written. A word this build does
/// not know changes nothing.
fn set_takes(state: &Rc<Shared>, app: &App, at: usize, word: &str) {
    let Some(takes) = Takes::from_key(word) else {
        return;
    };
    let mut st = state.borrow_mut();
    let Some(listed) = st.work.edit_in.apps.get_mut(at) else {
        return;
    };
    if listed.takes == takes {
        return;
    }
    listed.takes = takes;
    listed.other.remove("takes");
    tracing::info!("edit in: {} takes {}", listed.path.display(), takes.key());
    kept(&mut st, app);
}

/// The list's name for the app at `at`, as typed: kept (blank for the
/// name worked out), shown, and written.
fn set_label(state: &Rc<Shared>, app: &App, at: usize, text: &str) {
    let mut st = state.borrow_mut();
    let Some(listed) = st.work.edit_in.apps.get_mut(at) else {
        return;
    };
    let label = how::filled(text);
    let same = listed.label == label;
    if same && !st.work.edit_in.typed {
        return;
    }
    let listed = &mut st.work.edit_in.apps[at];
    listed.label = label;
    listed.other.remove("name");
    kept(&mut st, app);
}

/// The list's arguments for the app at `at`, as typed: kept (blank for
/// none), shown, and written.
fn set_args(state: &Rc<Shared>, app: &App, at: usize, text: &str) {
    let mut st = state.borrow_mut();
    let Some(listed) = st.work.edit_in.apps.get_mut(at) else {
        return;
    };
    let args = how::filled(text);
    let same = listed.args == args;
    if same && !st.work.edit_in.typed {
        return;
    }
    // Not what they are: arguments may hold a key.
    let listed = &mut st.work.edit_in.apps[at];
    tracing::info!("edit in: {}: arguments changed", listed.path.display());
    listed.args = args;
    listed.other.remove("args");
    kept(&mut st, app);
}

/// The name or (`args`) the arguments of the app at `at` as they are
/// being typed: kept, and written with the list as the field is left or
/// the sheet closes, whichever way it does.
fn typing(state: &Rc<Shared>, at: usize, args: bool, text: &str) {
    let mut st = state.borrow_mut();
    let edit_in = &mut st.work.edit_in;
    let Some(listed) = edit_in.apps.get_mut(at) else {
        return;
    };
    let to = if args {
        &mut listed.args
    } else {
        &mut listed.label
    };
    let text = how::filled(text);
    if *to != text {
        *to = text;
        edit_in.typed = true;
    }
}

/// Which of the apps offered are greyed, with `enabled` those that fit
/// the frame, `sends` those sent the raw, and `can_export` whether one
/// that needs an export could have it.
fn greyed(enabled: &[bool], sends: &[bool], can_export: bool) -> Vec<bool> {
    enabled
        .iter()
        .zip(sends)
        .map(|(&enabled, &sends)| !enabled || !(sends || can_export))
        .collect()
}

pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    app.on_edit_in_greyed(|enabled, sends, can_export| {
        use slint::Model;
        let all = |m: slint::ModelRc<bool>| m.iter().collect::<Vec<bool>>();
        let greyed = greyed(&all(enabled), &all(sends), can_export);
        Rc::new(slint::VecModel::from(greyed)).into()
    });
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_menu_edit_in(move |which| {
            if let (Some(app), Ok(which)) = (app_weak.upgrade(), usize::try_from(which)) {
                asked(&state, &app, &worker, which);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_add(move || {
            if let Some(app) = app_weak.upgrade() {
                choose(&state, &app);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_remove(move |at| {
            if let (Some(app), Ok(at)) = (app_weak.upgrade(), usize::try_from(at)) {
                remove(&state, &app, at);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_takes(move |at, word| {
            if let (Some(app), Ok(at)) = (app_weak.upgrade(), usize::try_from(at)) {
                set_takes(&state, &app, at, &word);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_label(move |at, text| {
            if let (Some(app), Ok(at)) = (app_weak.upgrade(), usize::try_from(at)) {
                set_label(&state, &app, at, &text);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_arguments(move |at, text| {
            if let (Some(app), Ok(at)) = (app_weak.upgrade(), usize::try_from(at)) {
                set_args(&state, &app, at, &text);
            }
        });
    }
    {
        let (state, app_weak) = (state.clone(), app.as_weak());
        app.on_edit_in_keep(move || {
            if let Some(app) = app_weak.upgrade() {
                let mut st = state.borrow_mut();
                if st.work.edit_in.typed {
                    kept(&mut st, &app);
                }
            }
        });
    }
    {
        let state = state.clone();
        app.on_edit_in_typing(move |at, args, text| {
            if let Ok(at) = usize::try_from(at) {
                typing(&state, at, args, &text);
            }
        });
    }
}

#[cfg(test)]
mod tests;
