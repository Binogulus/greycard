//! The Light section's Auto on several frames. Pressed with more than
//! one selected, the open frame takes it at once where its develop is
//! up; the others are developed one at a time on the worker
//! ([`Job::AutoLight`]), each under its own edit, and each takes its own
//! five sliders as one step of its own history, named as the button's.
//!
//! The window keeps the queue: a frame is sent once the one before has
//! landed, and only where it still stands as it did at the press, its
//! edit and its turn, which is looked at again as its light lands. So a
//! frame changed meanwhile is left as it is, and a Stop, a deletion, or
//! another folder needs nothing taken out of the worker's queue.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

use greycard_core::stop::Stop;
use greycard_edit::auto::LightChanges;
use greycard_edit::{Edit, Order};

use crate::jobs::Kind;
use crate::panel::browser::{chosen_frames, file_name, show_badges, show_thumb, thumb_turns};
use crate::panel::edit::read_edit;
use crate::panel::viewport;
use crate::versions::Key as Frame;
use crate::worker::{AutoLightJob, Job, NoAutoLight, Worker};
use crate::{App, Shared, State, tr};

#[derive(Debug, Default)]
pub(crate) struct All {
    run: Option<Run>,
    /// The last run's number, so an answer for one stopped is let go.
    runs: u64,
    /// The learned denoiser's blends for the ISOs of raws never developed,
    /// read off the window's thread before their run and kept for the
    /// session.
    pub(crate) blends: HashMap<PathBuf, f32>,
}

/// The frames of a press still to take their light, and what came of
/// the rest.
#[derive(Debug, Default)]
struct Run {
    id: u64,
    waiting: VecDeque<Waiting>,
    /// The one the worker has.
    sent: Option<Waiting>,
    stop: Stop,
    /// The frames done with, each once however often it was pressed on.
    ended: HashMap<Frame, End>,
}

/// A frame as it stood at the press.
#[derive(Debug, Clone)]
struct Waiting {
    frame: Frame,
    /// Its edit, with the ISO's blend an open would seed a raw never
    /// developed with; its line and the panel take the blend with the
    /// light, or at the open.
    edit: Edit,
    turn: u8,
    /// The press: its step stands in the session's order there.
    at: Order,
}

/// The open frame as the panel held it at the press, for what the user
/// does to it while the ISOs are read.
struct Open {
    frame: Frame,
    edit: Edit,
    turn: u8,
    /// Its line still waited for its ISO's blend.
    unseeded: bool,
}

impl Open {
    fn of(st: &State, app: &App) -> Option<Self> {
        let c = st.current.filter(|&c| on_panel(st, c))?;
        Some(Self {
            frame: st.key_of(c)?,
            edit: read_edit(app, &st.develop.edit, st.develop.target),
            turn: st.sidecar_at(c)?.turn,
            unseeded: crate::rows::wants_seed(st, c),
        })
    }

    /// Whether cell `c`, the same frame, was edited or turned since. What
    /// the engine adds is no change, as in [`as_pressed`].
    fn changed(&self, st: &State, app: &App, c: usize) -> bool {
        let now = if on_panel(st, c) {
            Some(read_edit(app, &st.develop.edit, st.develop.target))
        } else {
            st.line(c).and_then(|l| l.ready().cloned())
        };
        let Some(now) = now else {
            return true;
        };
        let mut pressed = self.edit.clone();
        pressed.retouch.take_sources(&now.retouch.patches);
        let strength = now.noise.learned_strength;
        let blend = (st.path_at(c)).and_then(|p| st.work.auto_light.blends.get(p));
        // The open's own develop may have brought the blend meanwhile.
        if self.unseeded
            && pressed.noise.learned_strength == Edit::default().noise.learned_strength
            && blend == Some(&strength)
        {
            pressed.noise.learned_strength = strength;
        }
        now != pressed || st.sidecar_at(c).is_none_or(|s| s.turn != self.turn)
    }
}

/// Where a selected frame's line stood at the press: the step it was at,
/// not its edit, so a selection of thousands costs a few numbers each.
/// What the engine adds to an edit, and the masks brought to the frame's
/// turn at an open, make no step and so are no change.
#[derive(PartialEq)]
struct Stood {
    step: u64,
    position: usize,
    /// With a turn still owed counted as made: an open makes it.
    turn: u8,
}

impl Stood {
    fn of(st: &State, c: usize) -> Option<Self> {
        let (line, sidecar) = (st.line(c)?, st.sidecar_at(c)?);
        Some(Self {
            step: line.current_order.tick(),
            position: line.position(),
            turn: sidecar.turn_owed.unwrap_or(sidecar.turn) % 4,
        })
    }
}

/// The selection at the press, kept over the read of the ISOs.
struct Press {
    /// The open frame by the panel's edit, which its line may not have yet.
    open: Option<Open>,
    stood: HashMap<Frame, Stood>,
}

impl Press {
    fn of(st: &State, app: &App, cells: &[usize]) -> Self {
        let loaded = cells.iter().filter(|&&c| crate::rows::is_loaded(st, c));
        Self {
            open: Open::of(st, app),
            stood: loaded
                .filter_map(|&c| Some((st.key_of(c)?, Stood::of(st, c)?)))
                .collect(),
        }
    }

    /// Whether `frame`, at cell `c` now, was edited or turned since; one
    /// opened since may have a change on the panel not yet a step.
    fn changed(&self, st: &State, app: &App, c: usize, frame: &Frame) -> bool {
        if let Some(open) = self.open.as_ref().filter(|o| o.frame == *frame) {
            return open.changed(st, app, c);
        }
        let Some(stood) = self.stood.get(frame) else {
            return false;
        };
        let panel = || read_edit(app, &st.develop.edit, st.develop.target);
        Stood::of(st, c).as_ref() != Some(stood)
            || (on_panel(st, c) && st.line(c).is_none_or(|l| *l.current() != panel()))
    }
}

#[derive(Debug, PartialEq)]
enum End {
    /// Auto's light is on it, set now or there already.
    Set,
    NotRaw,
    ReadOnly,
    /// Its root is offline: there, but not to be read or developed.
    Offline,
    /// Edited or turned between the press and its answer.
    Changed,
    /// No longer listed: deleted, moved, another folder's now, or behind
    /// a stack folded since.
    Gone,
    /// It could not be read or developed, and why.
    Failed(String),
}

impl Run {
    /// The raws done with, of the row's total.
    fn done(&self) -> usize {
        let raw = |e: &&End| !matches!(e, End::NotRaw | End::ReadOnly | End::Offline);
        self.ended.values().filter(raw).count()
    }

    fn failed(&self) -> Vec<(String, String)> {
        let failed = self.ended.iter().filter_map(|(frame, end)| match end {
            End::Failed(why) => Some((frame.said(), why.clone())),
            _ => None,
        });
        let mut failed: Vec<_> = failed.collect();
        failed.sort();
        failed
    }

    /// Whether the list has any of its files yet, the ones done with
    /// among them: none where another folder is open.
    fn listed(&self, st: &State) -> bool {
        let waiting = self.waiting.iter().chain(&self.sent).map(|w| &w.frame);
        let ours: HashSet<&std::path::Path> = (waiting.chain(self.ended.keys()))
            .map(|f| f.path.as_path())
            .collect();
        st.files.iter().any(|f| ours.contains(f.as_path()))
    }

    fn words(&self) -> String {
        let count = |end: &End| self.ended.values().filter(|e| *e == end).count();
        // Status line: Auto in the Light section, pressed on several frames
        let mut said = tr!("Auto set on {n} frame" | "Auto set on {n} frames" % count(&End::Set));
        let mut more = |n: usize, words: String| {
            if n > 0 {
                said.push_str(&words);
            }
        };
        let n = count(&End::NotRaw);
        // Status line: ends "Auto set on 74 frames", as the next five do
        more(n, tr!(", {n} not raw" | ", {n} not raw" % n));
        let n = count(&End::ReadOnly);
        more(n, tr!(", {n} read-only" | ", {n} read-only" % n));
        let n = count(&End::Offline);
        more(
            n,
            tr!(", {n} skipped (offline)" | ", {n} skipped (offline)" % n),
        );
        let n = count(&End::Changed);
        more(n, tr!(", {n} changed since" | ", {n} changed since" % n));
        let n = count(&End::Gone);
        more(n, tr!(", {n} skipped" | ", {n} skipped" % n));
        let n = self.failed().len();
        more(n, tr!(", {n} failed" | ", {n} failed" % n));
        said
    }
}

/// Whether Auto works on the file at `path`: a raw's alone.
fn takes_auto(path: &std::path::Path) -> bool {
    !greycard_core::picture::is_picture_path(path)
}

/// Whether the button works for the selection `chosen` whatever the open
/// frame is: several, a raw among them.
pub(crate) fn on_selection(st: &State, chosen: &[usize]) -> bool {
    chosen.len() > 1 && (chosen.iter()).any(|&c| st.path_at(c).is_some_and(|p| takes_auto(p)))
}

/// The button. One frame selected, or the frames in a view that takes no
/// Auto (culling, the export queue): the open frame's own.
pub(crate) fn pressed(state: &Rc<Shared>, app: &App, worker: &Rc<Worker>) {
    let frames: Vec<Frame> = {
        let mut st = state.borrow_mut();
        let chosen = chosen_frames(&st);
        if chosen.len() < 2 || st.culling.cull.is_some() || crate::panel::queue_view::frozen(&st) {
            viewport::auto_light(&mut st, app, worker);
            return;
        }
        chosen.into_iter().filter_map(|c| st.key_of(c)).collect()
    };
    crate::rows::request(
        state,
        app,
        worker,
        frames,
        crate::rows::Scope::Line,
        crate::rows::Request::AutoLight,
        Box::new(|state, app, worker, at| {
            // The ISOs of the raws never developed are read off this
            // thread first, and the run begins when they are in.
            let (unread, frames, press) = {
                let st = state.borrow();
                let cells: Vec<usize> = at.into_iter().flatten().collect();
                let frames = cells.iter().filter_map(|&c| st.key_of(c)).collect();
                let press = Press::of(&st, app, &cells);
                (blends_unread(&st, &cells), frames, press)
            };
            let read = !unread.is_empty();
            crate::rows::after_mosaics(
                state,
                app,
                worker,
                unread,
                frames,
                crate::rows::Scope::Line,
                crate::rows::Request::AutoLight,
                Box::new(move |state, app, worker, at| {
                    let cells: Vec<usize> = at.into_iter().flatten().collect();
                    let mut st = state.borrow_mut();
                    if read {
                        reading_said(&mut st, app);
                    }
                    begin(&mut st, app, worker, &cells, &press);
                }),
            );
        }),
    );
}

/// The raws among `cells` whose ISO's blend a run needs and the session
/// has not read, each file once.
fn blends_unread(st: &State, cells: &[usize]) -> Vec<crate::rows::Wanted> {
    use crate::rows::{is_loaded, is_offline, wants_seed};
    let known = &st.work.auto_light.blends;
    let mut once = HashSet::new();
    (cells.iter().copied())
        .filter(|&c| is_loaded(st, c) && !is_offline(st, c) && wants_seed(st, c))
        .filter_map(|c| st.path_at(c))
        .filter(|&p| !known.contains_key(p) && once.insert(p))
        .map(|p| crate::rows::Wanted::Blend(p.clone()))
        .collect()
}

/// The ISOs read: the line that said so goes, where it is still up. The
/// run says nothing there until it ends. A pick's line is the pick's.
fn reading_said(st: &mut State, app: &App) {
    if st.views.pick_pending.is_none()
        && let Some(line) = st.views.reading_line.take()
        && app.get_status() == line.as_str()
    {
        app.set_status("".into());
    }
}

/// Auto over `cells`, their sidecars read: added to the run under way,
/// if any, but for those it still has waiting. A frame changed since
/// `press` is left.
fn begin(st: &mut State, app: &App, worker: &Worker, cells: &[usize], press: &Press) {
    let at = Order::act();
    let mut run = st.work.auto_light.run.take().unwrap_or_else(|| {
        st.work.auto_light.runs += 1;
        Run {
            id: st.work.auto_light.runs,
            ..Run::default()
        }
    });
    for &c in cells {
        let Some(frame) = st.key_of(c) else {
            continue;
        };
        if (run.sent.iter().chain(&run.waiting)).any(|w| w.frame == frame) {
            continue;
        }
        if press.changed(st, app, c, &frame) {
            run.ended.insert(frame, End::Changed);
            continue;
        }
        match look(st, app, worker, c) {
            Err(end) => {
                run.ended.insert(frame, end);
            }
            Ok((edit, turn)) => {
                run.ended.remove(&frame);
                run.waiting.push_back(Waiting {
                    frame,
                    edit,
                    turn,
                    at,
                });
            }
        }
    }
    if !run.waiting.is_empty() && st.work.jobs.running_of(Kind::AutoLight).is_none() {
        // Jobs list: Auto in the Light section, on several frames
        let name = tr!("Auto light");
        st.work.jobs.start_work(name, 0, Kind::AutoLight, true);
    }
    st.work.auto_light.run = Some(run);
    next(st, app, worker);
}

/// Cell `c` as the press finds it: its edit and its turn where it has to
/// wait for a develop, or its end.
fn look(st: &mut State, app: &App, worker: &Worker, c: usize) -> Result<(Edit, u8), End> {
    if !st.path_at(c).is_some_and(|p| takes_auto(p)) {
        return Err(End::NotRaw);
    }
    if !crate::rows::is_loaded(st, c) {
        return Err(offline(st, c).unwrap_or_else(|| End::Failed(unread_words())));
    }
    if st.sidecar_at(c).is_some_and(|s| s.read_only()) {
        return Err(End::ReadOnly);
    }
    if on_panel(st, c) {
        // What the panel owes the history is recorded first, so the
        // frame is waited on as it is seen.
        let edit = read_edit(app, &st.develop.edit, st.develop.target);
        crate::panel::edit::save_edit(st, edit);
        if viewport::auto_light(st, app, worker) {
            return Err(End::Set);
        }
    }
    if let Some(end) = offline(st, c) {
        return Err(end);
    }
    // As a sync's target: an older build's sidecar brought up to date.
    crate::panel::browser::migrate_frame(st, c);
    let turn = st.sidecar_at(c).map(|s| s.turn);
    // None of a frame whose masks wait on its shape (§724).
    let edit = st.line(c).and_then(|l| l.ready().cloned());
    let (Some(turn), Some(mut edit)) = (turn, edit) else {
        return Err(End::Failed(tr!("its shape could not be read")));
    };
    if crate::rows::wants_seed(st, c)
        && let Some(blend) = (st.path_at(c)).and_then(|p| st.work.auto_light.blends.get(p))
    {
        edit.noise.learned_strength = *blend;
    }
    Ok((edit, turn))
}

/// Cell `c`'s end where its root is offline, said in the log.
fn offline(st: &State, c: usize) -> Option<End> {
    let root = crate::rows::offline_root(st, c)?;
    let name = st.path_at(c).map(|p| file_name(p)).unwrap_or_default();
    tracing::info!(
        "auto light: {name} skipped, {} being offline",
        root.display()
    );
    Some(End::Offline)
}

fn unread_words() -> String {
    tr!("its sidecar could not be read")
}

/// The panel holds cell `c`'s own edit, outside culling.
fn on_panel(st: &State, c: usize) -> bool {
    st.current == Some(c) && st.culling.cull.is_none() && crate::rows::panel_is_frames(st, c)
}

/// The cell of `w`'s frame and its edit, where the frame stands as it did
/// at the press, on the panel too, and may be written; its end where it
/// does not. A list read again since has its sidecar read here. What the
/// engine adds to an edit is no change of it: the ISO's blend, and the
/// sources it chose for repairs, which the edit given back has.
fn as_pressed(st: &mut State, app: &App, w: &Waiting) -> Result<(usize, Edit), End> {
    let c = st.find_cell(&w.frame).ok_or(End::Gone)?;
    if let Some(end) = offline(st, c) {
        return Err(end);
    }
    if !crate::rows::load_frame(st, app, c) {
        return Err(End::Failed(unread_words()));
    }
    let unseeded = crate::rows::wants_seed(st, c);
    let seeded = |mut edit: Edit| {
        // Any other value is the user's, on the panel and not yet saved.
        if unseeded && edit.noise.learned_strength == Edit::default().noise.learned_strength {
            edit.noise.learned_strength = w.edit.noise.learned_strength;
        }
        edit
    };
    let now = st.line(c).and_then(|l| l.ready().cloned());
    let now = seeded(now.ok_or(End::Changed)?);
    let mut pressed = w.edit.clone();
    pressed.retouch.take_sources(&now.retouch.patches);
    let writable = |s: &greycard_edit::Sidecar| s.turn == w.turn && !s.read_only();
    let panel = || seeded(read_edit(app, &st.develop.edit, st.develop.target));
    if now == pressed
        && st.sidecar_at(c).is_some_and(writable)
        && (!on_panel(st, c) || panel() == now)
    {
        Ok((c, now))
    } else {
        Err(End::Changed)
    }
}

/// A list came in: the run goes on after the export queue's view, whose
/// frames are not to be edited, and ends where none of its frames is
/// listed any more.
pub(crate) fn list_opened(st: &mut State, app: &App, worker: &Worker) {
    let run = st.work.auto_light.run.as_ref();
    let gone = run.is_some_and(|r| !r.listed(st)) && !crate::panel::queue_view::frozen(st);
    if gone && let Some(mut run) = st.work.auto_light.run.take() {
        // Status line and jobs list: the frames Auto still had waiting
        // are in no list now, another folder being open
        let why = tr!("Auto stopped: its frames are no longer listed");
        run.stop.stop();
        let left = run.sent.take().into_iter().chain(run.waiting.drain(..));
        run.ended.extend(left.map(|w| (w.frame, End::Gone)));
        end(st, app, worker, &run, Some(why));
        return;
    }
    next(st, app, worker);
}

/// The next frame that still stands as it did sent to the worker, or the
/// run ended after the last.
fn next(st: &mut State, app: &App, worker: &Worker) {
    if crate::panel::queue_view::frozen(st) {
        return;
    }
    let Some(mut run) = st.work.auto_light.run.take() else {
        return;
    };
    while run.sent.is_none()
        && let Some(mut w) = run.waiting.pop_front()
    {
        match as_pressed(st, app, &w) {
            Err(end) => {
                run.ended.insert(w.frame, end);
            }
            Ok((_, edit)) => {
                w.edit = edit;
                worker.send(Job::AutoLight(Box::new(AutoLightJob {
                    run: run.id,
                    frame: w.frame.clone(),
                    edit: w.edit.clone(),
                    turn: w.turn,
                    stop: run.stop.clone(),
                })));
                run.sent = Some(w);
            }
        }
    }
    if run.sent.is_none() {
        end(st, app, worker, &run, None);
        return;
    }
    if let Some(id) = st.work.jobs.running_of(Kind::AutoLight) {
        let done = run.done();
        let total = done + 1 + run.waiting.len();
        // Jobs list: Auto on several frames, by frames done
        let line = tr!("{done} of {total}", done = done, total = total);
        st.work.jobs.progress_of(id, done, total, line);
        st.work.jobs.show(app);
    }
    st.work.auto_light.run = Some(run);
}

/// `run` over, its account on the status line and on its row: `stopped`
/// says why where it did not reach its last frame.
fn end(st: &mut State, app: &App, worker: &Worker, run: &Run, stopped: Option<String>) {
    let cut = stopped.is_some();
    let said = match stopped {
        Some(why) => format!("{why}; {}", run.words()),
        None => run.words(),
    };
    tracing::info!("auto light: {said}");
    if let Some(id) = st.work.jobs.running_of(Kind::AutoLight) {
        st.work.jobs.keep_failures(id, &run.failed());
        st.work.jobs.finish(id, cut, said.clone());
        st.work.jobs.show(app);
        worker.auto_light_over();
    }
    app.set_status(said.into());
}

/// The row's Stop: the frames done keep their light, and the one in hand
/// and those waiting stay as they were.
pub(crate) fn stop(st: &mut State, app: &App, worker: &Worker) {
    if let Some(run) = st.work.auto_light.run.take() {
        run.stop.stop();
        // Status line and jobs list: Auto on several frames, by its Stop
        end(st, app, worker, &run, Some(tr!("Auto stopped")));
    }
}

/// The worker's answer for `frame` of run `id`: its light set where the
/// frame still stands as it was sent, and the next one sent.
pub(crate) fn landed(
    st: &mut State,
    app: &App,
    worker: &Worker,
    id: u64,
    frame: &Frame,
    found: Result<LightChanges, NoAutoLight>,
) {
    let frozen = crate::panel::queue_view::frozen(st);
    let Some(run) = (st.work.auto_light.run.as_mut()).filter(|r| r.id == id) else {
        return;
    };
    let Some(w) = run.sent.take_if(|w| w.frame == *frame) else {
        return;
    };
    // The export queue's frames are not to be edited: read again once
    // its view is left.
    if frozen {
        run.waiting.push_front(w);
        return;
    }
    let end = match (as_pressed(st, app, &w), found) {
        (Err(end), _) => end,
        (Ok((c, edit)), Ok(set)) => {
            Order::during(w.at, || put(st, app, worker, c, edit, &set));
            End::Set
        }
        (Ok(_), Err(NoAutoLight::NotRaw)) => End::NotRaw,
        (Ok(_), Err(NoAutoLight::Stopped)) => End::Failed("stopped".into()),
        (Ok(_), Err(NoAutoLight::Failed(why))) => {
            tracing::warn!("auto light: {}: {why}", file_name(&w.frame.path));
            End::Failed(why)
        }
    };
    if let Some(run) = st.work.auto_light.run.as_mut() {
        run.ended.insert(w.frame, end);
    }
    next(st, app, worker);
}

/// `set` on cell `c`, whose edit is `edit`: a step of its history and
/// its sidecar written, through the panel where the frame is on it.
/// Nothing where the light is Auto's already.
fn put(st: &mut State, app: &App, worker: &Worker, c: usize, edit: Edit, set: &LightChanges) {
    let mut auto = edit.clone();
    auto.light = set.applied(&edit.light);
    if auto == edit {
        return;
    }
    let blend = edit.noise.learned_strength;
    let seeded = crate::rows::seed_landed(st, c, blend);
    if on_panel(st, c) {
        if seeded {
            crate::panel::edit::blend_landed(st, app, blend);
        }
        viewport::record_auto_light(st, c, edit, auto);
        // Not by the user's hand now: Cull drawn developed stays on.
        crate::panel::history::take_current_settled(st, app, worker);
        return;
    }
    if let Some(mut line) = st.line_mut(c) {
        line.record_as(auto, Some(greycard_edit::history::AUTO_LIGHT.to_string()));
    }
    if let Some(file) = st.file_at(c) {
        crate::sidecars::write_file(st, file);
    }
    let (turns, flip) = thumb_turns(st, app, c);
    show_thumb(st, app, c, turns, flip);
    show_badges(st, app, c);
}

#[cfg(test)]
mod tests;
