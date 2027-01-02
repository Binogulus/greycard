//! Auto over a selection, the worker's answers fed in by the test: what
//! each frame takes, and what is left alone and counted.

use std::path::PathBuf;
use std::rc::Rc;

use greycard_edit::auto::LightChanges;
use greycard_edit::history::AUTO_LIGHT;

use super::*;
use crate::testing::{folder, settle, state_for, window};
use crate::worker::Outcome;

struct Batch {
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
}

impl Batch {
    /// `files` in a window, the first open with no develop up, and all
    /// of them selected.
    fn of(files: Vec<PathBuf>) -> Self {
        let app = window(files.len());
        let all = (0..files.len()).collect();
        let (state, worker) = state_for(&app, files);
        app.invoke_select(0);
        settle(&app);
        let batch = Self { app, state, worker };
        batch.pick(all);
        batch
    }

    fn pick(&self, cells: Vec<usize>) {
        let mut st = self.state.borrow_mut();
        st.views.picked = cells;
        crate::panel::browser::show_set(&mut st, &self.app);
    }

    fn press(&self) {
        self.app.invoke_light_auto();
        crate::rows::land_pending(&self.state, &self.app, &self.worker);
    }

    /// The frame the worker has and the run it is for.
    fn sent(&self) -> Option<(u64, Frame)> {
        let st = self.state.borrow();
        let run = st.work.auto_light.run.as_ref()?;
        Some((run.id, run.sent.as_ref()?.frame.clone()))
    }

    fn sent_cell(&self) -> Option<usize> {
        let (_, frame) = self.sent()?;
        self.state.borrow().find_cell(&frame)
    }

    fn answer_with(&self, run: u64, frame: Frame, found: Result<LightChanges, NoAutoLight>) {
        let mut st = self.state.borrow_mut();
        landed(&mut st, &self.app, &self.worker, run, &frame, found);
    }

    /// The worker's answer for the frame it has: `exposure`.
    fn answer(&self, exposure: f32) {
        let (run, frame) = self.sent().expect("a frame sent");
        self.answer_with(run, frame, Ok(light(exposure)));
    }

    /// Cell `c`'s exposure and its steps' names, the current one's last.
    fn line(&self, c: usize) -> (f32, Vec<Option<String>>) {
        let st = self.state.borrow();
        let line = st.line(c).expect("a line");
        let steps = line.history.iter().map(|s| s.label());
        let names = steps.chain([line.current_label()]);
        let names = names.map(|n| n.map(String::from)).collect();
        (line.current().light.exposure, names)
    }

    fn autos(&self, c: usize) -> usize {
        let is = |n: &&Option<String>| n.as_deref() == Some(AUTO_LIGHT);
        self.line(c).1.iter().filter(is).count()
    }

    fn status(&self) -> String {
        self.app.get_status().to_string()
    }
}

fn light(exposure: f32) -> LightChanges {
    LightChanges {
        exposure,
        ..LightChanges::default()
    }
}

#[test]
fn each_frame_takes_its_own_light_in_one_step() {
    let b = Batch::of(folder(3));
    b.press();
    for (c, exposure) in [(0, 0.5), (1, 1.0), (2, -0.5)] {
        assert_eq!(b.sent_cell(), Some(c));
        b.answer(exposure);
    }
    assert!(b.sent().is_none());
    for (c, exposure) in [(0, 0.5), (1, 1.0), (2, -0.5)] {
        assert_eq!((b.line(c).0, b.autos(c)), (exposure, 1), "frame {c}");
    }
    assert_eq!(b.app.get_exposure(), 0.5, "the open one on the panel");
    assert_eq!(b.status(), "Auto set on 3 frames");

    // The same light again is no step.
    b.press();
    for exposure in [0.5, 1.0, -0.5] {
        b.answer(exposure);
    }
    assert_eq!([0, 1, 2].map(|c| b.autos(c)), [1; 3]);
    assert_eq!(b.status(), "Auto set on 3 frames");
}

#[test]
fn a_picture_is_left_alone_and_a_raw_beside_it_is_not() {
    let mut files = folder(2);
    files.insert(0, "/nowhere/a.jpg".into());
    let b = Batch::of(files);
    assert!(b.app.get_set_has_raw(), "the button works over the JPEG");
    b.press();
    assert_eq!(b.sent_cell(), Some(1));
    b.answer(1.0);
    b.answer(1.0);
    assert_eq!([0, 1, 2].map(|c| b.autos(c)), [0, 1, 1]);
    assert_eq!(b.status(), "Auto set on 2 frames, 1 not raw");
    // Pressed twice, each frame is counted once.
    b.press();
    b.answer(0.5);
    b.press();
    b.answer(0.5);
    b.answer(0.5);
    assert_eq!(b.status(), "Auto set on 2 frames, 1 not raw");
    b.pick(vec![0]);
    assert!(!b.app.get_set_has_raw());
}

#[test]
fn a_frame_changed_turned_or_gone_meanwhile_is_left() {
    let b = Batch::of(folder(6));
    let exposed = |c: usize, exposure: f32| {
        let mut st = b.state.borrow_mut();
        let mut edit = st.line(c).unwrap().current().clone();
        edit.light.exposure = exposure;
        st.line_mut(c).unwrap().record(edit);
    };
    b.press();
    b.answer(1.0);
    // The one in hand changed, then three waiting.
    assert_eq!(b.sent_cell(), Some(1));
    exposed(1, 0.25);
    b.state.borrow_mut().sidecars[2].turn = 1;
    exposed(3, 0.75);
    b.state.borrow_mut().files[4] = "/nowhere/else.CR3".into();
    b.answer(1.0);
    assert_eq!(b.sent_cell(), Some(5));
    // Turned while the worker has it.
    b.state.borrow_mut().sidecars[5].turn = 3;
    b.answer(1.0);
    assert_eq!([0, 1, 2, 3, 4, 5].map(|c| b.autos(c)), [1, 0, 0, 0, 0, 0]);
    assert_eq!((b.line(1).0, b.line(3).0), (0.25, 0.75));
    assert_eq!(
        b.status(),
        "Auto set on 1 frame, 4 changed since, 1 skipped"
    );
}

#[test]
fn a_slider_moved_on_the_open_frame_and_not_yet_saved_is_a_change() {
    let b = Batch::of(folder(2));
    b.press();
    assert_eq!(b.sent_cell(), Some(0));
    b.app.set_exposure(0.4);
    b.answer(1.0);
    assert_eq!(b.app.get_exposure(), 0.4);
    assert_eq!(b.autos(0), 0);
    b.answer(1.0);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 changed since");
}

/// On a raw never developed too, whose line still waits for the ISO's
/// blend: a Denoise strength moved is the user's, at any ISO.
#[test]
fn a_denoise_strength_moved_on_a_fresh_raw_is_a_change() {
    for iso in [None, Some(200), Some(6400)] {
        let dir = crate::testing::scratch_dir(&format!("auto-strength-{iso:?}"));
        let files: Vec<_> = (0..2).map(|i| dir.join(format!("{i}.dng"))).collect();
        for f in &files {
            let scene = |x: usize, y: usize| crate::testing::textured(x, y, 48);
            let mut dng = crate::testing::LinearDng::of("Greycard", "Test Body", &scene);
            dng.iso = iso;
            dng.write(f, 48, 32);
        }
        let b = Batch::of(files);
        b.press();
        assert_eq!(b.sent_cell(), Some(0));
        let blend = greycard_edit::Noise::blend_for_iso(iso.map(u32::from));
        let sent = |st: &State| st.work.auto_light.run.as_ref()?.sent.clone();
        let sent = sent(&b.state.borrow()).unwrap().edit;
        assert_eq!(sent.noise.learned_strength, blend, "{iso:?}");
        b.app.set_denoise_learned_strength(0.6);
        b.answer(1.0);
        assert_eq!(b.app.get_denoise_learned_strength(), 0.6, "{iso:?}");
        assert_eq!(b.autos(0), 0, "{iso:?}");
        b.answer(1.0);
        assert_eq!(b.status(), "Auto set on 1 frame, 1 changed since");
    }
}

/// Two raws never developed, at ISO 200.
fn fresh_raws(what: &str) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    let files: Vec<_> = (0..2).map(|i| dir.join(format!("{i}.dng"))).collect();
    for f in &files {
        let scene = |x: usize, y: usize| crate::testing::textured(x, y, 48);
        let mut dng = crate::testing::LinearDng::of("Greycard", "Test Body", &scene);
        dng.iso = Some(200);
        dng.write(f, 48, 32);
    }
    (dir, files)
}

/// The open frame is the user's while the ISOs are read: what is done to
/// it then is a change since the press.
#[test]
fn the_open_frame_changed_while_the_isos_are_read_is_left() {
    let (_dir, files) = fresh_raws("auto-isos-changed");
    let b = Batch::of(files);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    b.app.invoke_light_auto();
    b.app.set_exposure(0.4);
    crate::rows::land_pending(&b.state, &b.app, &b.worker);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
    assert_eq!(b.sent_cell(), Some(1));
    b.answer(1.0);
    assert!(b.sent().is_none());
    assert_eq!(b.app.get_exposure(), 0.4);
    assert_eq!([0, 1].map(|c| b.autos(c)), [0, 1]);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 changed since");
}

/// So is one of the selection opened while they are read.
#[test]
fn a_frame_opened_and_changed_while_the_isos_are_read_is_left() {
    let (_dir, files) = fresh_raws("auto-isos-opened");
    let b = Batch::of(files);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    b.app.invoke_light_auto();
    b.app.invoke_select(1);
    settle(&b.app);
    assert_eq!(b.state.borrow().current, Some(1), "opened at once");
    b.app.set_exposure(0.4);
    crate::rows::land_pending(&b.state, &b.app, &b.worker);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
    assert_eq!(b.sent_cell(), Some(0));
    b.answer(1.0);
    assert!(b.sent().is_none());
    assert_eq!(b.app.get_exposure(), 0.4);
    assert_eq!([0, 1].map(|c| b.autos(c)), [1, 0]);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 changed since");
}

/// Opened alone, and its blend brought by the open, it takes its light.
#[test]
fn a_frame_only_opened_while_the_isos_are_read_is_no_change() {
    let (_dir, files) = fresh_raws("auto-isos-only-opened");
    let b = Batch::of(files);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    b.app.invoke_light_auto();
    b.app.invoke_select(1);
    settle(&b.app);
    {
        let mut st = b.state.borrow_mut();
        let blend = greycard_edit::Noise::blend_for_iso(Some(200));
        assert!(crate::rows::seed_landed(&mut st, 1, blend));
        crate::panel::edit::blend_landed(&mut st, &b.app, blend);
    }
    crate::rows::land_pending(&b.state, &b.app, &b.worker);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
    for c in [0, 1] {
        assert_eq!(b.sent_cell(), Some(c));
        b.answer(1.0);
    }
    assert_eq!([0, 1].map(|c| b.autos(c)), [1, 1]);
    assert_eq!(b.status(), "Auto set on 2 frames");
}

/// The blend its own open brings meanwhile is the engine's, no change.
#[test]
fn the_open_frames_blend_landing_while_the_isos_are_read_is_no_change() {
    let (_dir, files) = fresh_raws("auto-isos-blend");
    let b = Batch::of(files);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    b.app.invoke_light_auto();
    {
        let mut st = b.state.borrow_mut();
        let blend = greycard_edit::Noise::blend_for_iso(Some(200));
        assert!(crate::rows::seed_landed(&mut st, 0, blend));
        crate::panel::edit::blend_landed(&mut st, &b.app, blend);
    }
    crate::rows::land_pending(&b.state, &b.app, &b.worker);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
    assert_eq!(b.sent_cell(), Some(0));
    b.answer(1.0);
    b.answer(1.0);
    assert_eq!([0, 1].map(|c| b.autos(c)), [1, 1]);
    assert_eq!(b.status(), "Auto set on 2 frames");
}

/// The press returns with the reads out; the run begins once they are
/// in, its steps standing at the press.
#[test]
fn the_isos_of_fresh_raws_are_read_off_the_windows_thread() {
    let (_dir, files) = fresh_raws("auto-isos");
    let b = Batch::of(files);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(true));
    b.app.invoke_light_auto();
    assert!(b.sent().is_none(), "nothing begun");
    assert_eq!(b.status(), "reading 2 frames...");
    assert_eq!(b.state.borrow().views.loads.whats(), ["Auto light"]);
    let after = Order::act();
    let land = || crate::rows::land_pending(&b.state, &b.app, &b.worker);
    assert_eq!(land(), 1);
    assert_eq!(b.status(), "", "the reading line gone");
    for c in [0, 1] {
        assert_eq!(b.sent_cell(), Some(c));
        {
            let st = b.state.borrow();
            let sent = st.work.auto_light.run.as_ref().unwrap().sent.as_ref();
            let sent = sent.unwrap();
            let blend = greycard_edit::Noise::blend_for_iso(Some(200));
            assert_eq!(sent.edit.noise.learned_strength, blend);
            assert!(sent.at.tick() < after.tick());
        }
        b.answer(1.0);
    }
    assert_eq!(b.status(), "Auto set on 2 frames");
    // Nothing left to read: the next press begins at once.
    b.app.invoke_light_auto();
    assert_eq!(b.sent_cell(), Some(0));
    assert_eq!(land(), 0);
    crate::rows::HOLD_MOSAICS.with(|h| h.set(false));
}

#[test]
fn a_frame_opened_meanwhile_takes_its_light_through_the_panel() {
    let b = Batch::of(folder(3));
    b.press();
    b.answer(0.5);
    b.app.invoke_select(1);
    settle(&b.app);
    assert_eq!(b.sent_cell(), Some(1));
    b.answer(1.0);
    assert_eq!((b.line(1).0, b.autos(1)), (1.0, 1));
    assert_eq!(b.app.get_exposure(), 1.0);
    // The rest go on with one frame selected.
    b.answer(-0.5);
    assert_eq!((b.line(2).0, b.autos(2)), (-0.5, 1));
}

#[test]
fn a_read_only_frame_is_not_written() {
    let dir = crate::testing::scratch_dir("auto-read-only");
    let files: Vec<PathBuf> = ["a", "b"].map(|n| dir.join(format!("{n}.CR3"))).to_vec();
    let newer = r#"{"floors": {"read": 10, "write": N}, "current": {"version": N}}"#
        .replace('N', &(greycard_edit::Floors::KNOWN + 1).to_string());
    let sidecar = greycard_edit::Sidecar::path_for(&files[1]);
    std::fs::write(&sidecar, &newer).unwrap();
    let b = Batch::of(files);
    {
        let mut st = b.state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.placement = greycard_edit::Placement::Beside;
        assert!(crate::rows::reread_file(&mut st, &b.app, 1));
        assert!(st.sidecars[1].read_only());
    }
    b.press();
    b.answer(1.0);
    assert!(b.sent().is_none());
    assert_eq!(b.autos(1), 0);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 read-only");
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), newer);
}

#[test]
fn a_version_takes_its_own_light() {
    let b = Batch::of(folder(2));
    b.app.invoke_version_new_asked(false, false);
    b.app.invoke_collection_sheet_done();
    b.pick(vec![0, 1]);
    b.press();
    let mut exposure = 0.0;
    while let Some(c) = b.sent_cell() {
        exposure += 0.5;
        b.answer(exposure);
        assert_eq!((b.line(c).0, b.autos(c)), (exposure, 1));
    }
    assert_eq!(exposure, 1.0, "the file's own line and its version");
    assert_ne!(b.line(0).0, b.line(1).0);
}

#[test]
fn a_stop_keeps_the_ones_done_and_leaves_the_rest() {
    let b = Batch::of(folder(4));
    b.press();
    b.answer(1.0);
    let (run, frame) = b.sent().unwrap();
    let stop = {
        let st = b.state.borrow();
        st.work.auto_light.run.as_ref().unwrap().stop.clone()
    };
    let id = b.state.borrow().work.jobs.running_of(Kind::AutoLight);
    b.app.invoke_job_stopped(id.expect("its row"));
    assert!(stop.is_stopped(), "the one in hand told");
    assert_eq!(b.status(), "Auto stopped; Auto set on 1 frame");
    assert!(
        b.state
            .borrow()
            .work
            .jobs
            .running_of(Kind::AutoLight)
            .is_none()
    );

    // Another press; the stopped run's late answer is not its.
    b.press();
    b.answer(1.0);
    assert_eq!(b.sent().unwrap().1, frame);
    b.answer_with(run, frame, Ok(light(2.0)));
    assert_eq!([0, 1, 2, 3].map(|c| b.autos(c)), [1, 0, 0, 0]);
}

#[test]
fn a_press_while_it_runs_adds_only_the_frames_not_waiting() {
    let b = Batch::of(folder(3));
    b.pick(vec![0, 1]);
    b.press();
    b.press();
    b.pick(vec![0, 1, 2]);
    b.press();
    for _ in 0..3 {
        b.answer(1.0);
    }
    assert!(b.sent().is_none(), "each once");
    assert_eq!([0, 1, 2].map(|c| b.autos(c)), [1; 3]);
    assert_eq!(b.status(), "Auto set on 3 frames");
}

#[test]
fn a_frame_that_cannot_be_read_is_counted_and_the_next_goes_on() {
    let b = Batch::of(folder(2));
    b.press();
    let (run, frame) = b.sent().unwrap();
    b.answer_with(run, frame, Err(NoAutoLight::Failed("a bad file".into())));
    b.answer(1.0);
    assert_eq!([0, 1].map(|c| b.autos(c)), [0, 1]);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 failed");
}

#[test]
fn a_frame_whose_root_is_offline_is_skipped_and_has_not_failed() {
    let mut files = folder(1);
    files.extend(["a", "b"].map(|n| PathBuf::from(format!("/gone/{n}.CR3"))));
    let b = Batch::of(files);
    {
        let mut st = b.state.borrow_mut();
        st.views.library.offline.insert("/gone".into());
        // Its sidecar was never read, its row standing in.
        st.from_row[1].read = false;
    }
    b.press();
    assert_eq!(b.sent_cell(), Some(0));
    b.answer(1.0);
    assert!(b.sent().is_none());
    assert_eq!(b.autos(2), 0);
    assert_eq!(b.status(), "Auto set on 1 frame, 2 skipped (offline)");
}

#[test]
fn a_root_gone_offline_during_the_run_is_no_failure() {
    let b = Batch::of(folder(2));
    b.press();
    let (run, frame) = b.sent().unwrap();
    let root = PathBuf::from("/nowhere");
    b.state.borrow_mut().views.library.offline.insert(root);
    b.answer_with(run, frame, Err(NoAutoLight::Failed("no file".into())));
    assert!(b.sent().is_none());
    assert_eq!(b.status(), "Auto set on 0 frames, 2 skipped (offline)");

    // None that can run: no row, and the same words.
    b.press();
    let row = b.state.borrow().work.jobs.running_of(Kind::AutoLight);
    assert!(row.is_none());
    assert_eq!(b.status(), "Auto set on 0 frames, 2 skipped (offline)");
}

/// The button says at the pointer that it works on the selection, and
/// nothing with one frame selected.
#[test]
fn the_button_says_it_works_on_the_selection() {
    use slint::ComponentHandle;
    use slint::platform::WindowEvent;
    let b = Batch::of(folder(2));
    let size = slint::LogicalSize::new(1500.0, 950.0);
    b.app.window().set_size(size);
    b.app.set_raw_input(true);
    b.app.set_collapsed_light(false);
    let over = || {
        settle(&b.app);
        crate::testing::header(&b.app, "LightSection");
        let id = "Section::action-button";
        let (at, size) = crate::testing::section_bounds(&b.app, "LightSection", id);
        let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
        b.app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(800));
        slint::platform::update_timers_and_animations();
        b.app.get_tip_text().to_string()
    };
    assert_eq!(over(), "Sets each selected raw from its own picture");
    b.pick(vec![0]);
    assert_eq!(over(), "");
}

/// The answer comes by the worker's outcome.
#[test]
fn the_outcome_reaches_the_run() {
    let b = Batch::of(folder(2));
    crate::WORKER.with(|w| *w.borrow_mut() = Some(b.worker.clone()));
    b.press();
    let (run, frame) = b.sent().unwrap();
    let found = Ok(light(1.0));
    crate::panel::deliver::deliver(&b.app, Outcome::AutoLight { run, frame, found });
    crate::WORKER.with(|w| *w.borrow_mut() = None);
    assert_eq!(b.autos(0), 1);
}

#[test]
fn the_last_frame_waiting_deleted_ends_the_run_as_any() {
    let b = Batch::of(folder(2));
    b.press();
    b.state.borrow_mut().files[1] = "/nowhere/else.CR3".into();
    b.answer(1.0);
    assert_eq!(b.status(), "Auto set on 1 frame, 1 skipped");
}

/// Files of a scratch folder with nothing in them, as a folder open.
fn on_disk(what: &str, n: usize) -> (crate::testing::Scratch, Vec<PathBuf>) {
    let dir = crate::testing::scratch_dir(what);
    let files: Vec<PathBuf> = (0..n).map(|i| dir.join(format!("{i}.CR3"))).collect();
    for f in &files {
        std::fs::write(f, b"").unwrap();
    }
    (dir, files)
}

fn exposures(b: &Batch) -> Vec<(f32, usize)> {
    (0..b.state.borrow().cells.len())
        .map(|c| (b.line(c).0, b.autos(c)))
        .collect()
}

#[test]
fn the_export_queues_view_holds_the_run_until_it_is_left() {
    use crate::panel::queue_view;
    let (_dir, files) = on_disk("auto-queue", 3);
    let b = Batch::of(files);
    {
        let mut st = b.state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.placement = greycard_edit::Placement::Beside;
    }
    let land = || {
        crate::roots::land_sent(&b.state, &b.app, &b.worker);
        crate::rows::land_pending(&b.state, &b.app, &b.worker);
    };
    b.press();
    b.answer(0.5);
    let (run, frame) = b.sent().unwrap();
    crate::roots::open_view(&b.state, &b.app, &b.worker, crate::roots::View::Queue);
    land();
    assert!(queue_view::frozen(&b.state.borrow()));
    b.answer_with(run, frame, Ok(light(1.0)));
    let rows = |b: &Batch| b.state.borrow().work.jobs.running_of(Kind::AutoLight);
    assert!(rows(&b).is_some(), "the run waits");
    assert!(b.sent().is_none(), "and nothing is developed for it");
    queue_view::leave(&b.state, &b.app, &b.worker, true);
    land();
    assert_eq!(b.sent_cell(), Some(1));
    b.answer(1.0);
    b.answer(-0.5);
    assert_eq!(exposures(&b), [(0.5, 1), (1.0, 1), (-0.5, 1)]);
    assert_eq!(b.status(), "Auto set on 3 frames");
}

#[test]
fn another_list_ends_the_run_at_once() {
    let (_dir, files) = on_disk("auto-closed", 3);
    let b = Batch::of(files);
    b.press();
    b.answer(1.0);
    let stop = {
        let st = b.state.borrow();
        st.work.auto_light.run.as_ref().unwrap().stop.clone()
    };
    crate::roots::open_nothing(&b.state, &b.app, &b.worker);
    assert!(stop.is_stopped(), "the one in hand told");
    assert!(b.sent().is_none());
    let rows = b.state.borrow().work.jobs.running_of(Kind::AutoLight);
    assert!(rows.is_none());
    assert_eq!(
        b.status(),
        "Auto stopped: its frames are no longer listed; Auto set on 1 frame, 2 skipped"
    );
}

#[test]
fn a_light_landing_in_cull_drawn_developed_leaves_it_on() {
    let b = Batch::of(folder(2));
    b.press();
    crate::panel::cull::enter_developed(&mut b.state.borrow_mut(), &b.app);
    b.answer(1.0);
    assert!(b.state.borrow().culling.developed.is_some());
    assert!(b.app.get_cull_developed());
    assert_eq!((b.line(0).0, b.autos(0)), (1.0, 1));
    assert_eq!(b.app.get_exposure(), 1.0);
}

#[test]
fn a_source_the_engine_chose_meanwhile_is_no_change() {
    use greycard_edit::retouch::Patch;
    let b = Batch::of(folder(2));
    let patch = Patch {
        id: 1,
        points: vec![[0.5, 0.5]],
        radius: 0.1,
        ..Patch::default()
    };
    {
        let mut st = b.state.borrow_mut();
        let mut edit = Edit::default();
        edit.retouch.enabled = true;
        edit.retouch.patches = vec![patch.clone()];
        st.line_mut(1).unwrap().record(edit);
    }
    b.press();
    let chosen = Patch {
        source: Some([0.2, 0.2]),
        ..patch
    };
    let sources = std::slice::from_ref(&chosen);
    let took = (b.state.borrow_mut().line_mut(1)).is_some_and(|mut l| l.take_sources(sources));
    assert!(took);
    b.answer(0.5);
    b.answer(1.0);
    assert_eq!((b.line(1).0, b.autos(1)), (1.0, 1));
    let st = b.state.borrow();
    let line = st.line(1).unwrap();
    assert_eq!(line.current().retouch.patches[0].source, chosen.source);
}

/// The steps stand at the press, before what the user did after it.
#[test]
fn a_step_stands_at_the_press_in_the_sessions_order() {
    let b = Batch::of(folder(2));
    b.press();
    let after = Order::act();
    b.answer(0.5);
    b.answer(1.0);
    let st = b.state.borrow();
    for c in [0, 1] {
        assert!(st.line(c).unwrap().current_order.tick() < after.tick());
    }
}

#[test]
fn the_light_of_a_frame_not_open_is_written() {
    let (_dir, files) = on_disk("auto-written", 2);
    let b = Batch::of(files.clone());
    {
        let mut st = b.state.borrow_mut();
        st.window.write_sidecars = true;
        st.window.placement = greycard_edit::Placement::Beside;
    }
    b.press();
    b.answer(0.5);
    b.answer(1.0);
    let sidecar = greycard_edit::Sidecar::path_for(&files[1]);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !sidecar.exists() {
        assert!(std::time::Instant::now() < until, "written");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let said = std::fs::read_to_string(&sidecar).unwrap();
    assert!(said.contains(AUTO_LIGHT), "{said}");
}
