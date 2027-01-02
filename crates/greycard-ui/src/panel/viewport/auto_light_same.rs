//! The light the worker reads for a frame that isn't open
//! ([`Job::AutoLight`]) is what the button sets with the frame open and
//! finished: its fills made, its depth in, its whole sharpen done. The
//! worker is a real one on small DNGs, its models stand-ins, and the
//! button reads the window's own renderer.

use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use greycard_core::stop::Stop;
use greycard_edit::retouch::Patch;
use greycard_edit::{Edit, Light};

use crate::testing::{LinearDng, heard_worker, settle, window};
use crate::versions::Key;
use crate::worker::{AutoLightJob, DepthReport, Developed, Job, Outcome, Worker};
use crate::{App, Shared, WORKER};

const WAIT: Duration = Duration::from_secs(120);

/// How far apart the two may be on a slider: one of its steps, 0.01.
const APART: f32 = 0.011;

/// A depth that grows down the frame, with no model run.
fn depth(rgb: &greycard_ai::Rgb8) -> greycard_ai::depth::Raw {
    let (w, h) = greycard_ai::depth::input_size(rgb.width, rgb.height);
    greycard_ai::depth::Raw {
        width: w,
        height: h,
        depth: (0..w * h)
            .map(|i| 1.0 + 4.0 * (i / w) as f32 / h as f32)
            .collect(),
        sky: vec![0.0; w * h],
    }
}

/// Two files alike, the first to be opened and the second never.
struct Bench {
    app: App,
    state: Rc<Shared>,
    worker: Rc<Worker>,
    heard: Receiver<Outcome>,
    files: Vec<std::path::PathBuf>,
    on_gpu: bool,
    dir: crate::testing::Scratch,
}

impl Drop for Bench {
    /// The device goes with the test, a failing one too.
    fn drop(&mut self) {
        WORKER.with(|w| *w.borrow_mut() = None);
        if let Ok(mut st) = self.state.try_borrow_mut() {
            st.develop.renderer = None;
            st.develop.pending = None;
        }
        self.worker.stop();
        crate::testing::remove_dir_retry(&self.dir);
    }
}

/// How a test's file is written.
type Write<'a> = &'a dyn Fn(&std::path::Path);

fn plain(path: &std::path::Path) {
    // Wide enough that Auto reads one pixel in two.
    crate::testing::linear_dng(path, SIZE.0, SIZE.1, "Greycard", "Test Body");
}

const SIZE: (usize, usize) = (1100, 700);

impl Bench {
    /// The engine's ops on `gpu`'s device where `on_gpu`; the picture is
    /// drawn from it either way.
    fn new(what: &str, gpu: &greycard_gpu::Context, on_gpu: bool, write: Write) -> Self {
        let dir = crate::testing::scratch_dir(what);
        let files: Vec<_> = ["a", "b"].map(|n| dir.join(format!("{n}.dng"))).to_vec();
        write(&files[0]);
        std::fs::copy(&files[0], &files[1]).unwrap();
        let app = window(files.len());
        let (worker, heard) = heard_worker();
        worker.models_by_test(greycard_ai::Store::at(dir.join("models")));
        worker.fill_by_test(0.5);
        worker.depth_by_test(depth);
        worker.lenses_by_test(profiles());
        if on_gpu {
            worker.set_gpu(gpu.device(), gpu.queue());
        }
        WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
        let state = crate::testing::state_with(&app, files.clone(), worker.clone());
        state.borrow_mut().develop.renderer =
            Some(crate::render::Renderer::new(gpu.device(), gpu.queue()));
        crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
        settle(&app);
        Self {
            app,
            state,
            worker,
            heard,
            files,
            on_gpu,
            dir,
        }
    }

    fn hear(&self, until: Instant) -> Outcome {
        let left = until.saturating_duration_since(Instant::now());
        self.heard.recv_timeout(left).expect("the worker answers")
    }

    /// The frame opened under `edit` at `turn`, waited on until its
    /// develop is finished, and the button pressed: the light it set.
    fn button(&self, edit: &Edit, turn: u8) -> Light {
        {
            let mut st = self.state.borrow_mut();
            st.sidecars[0].turn = turn;
            st.sidecars[0].record(edit.clone());
        }
        self.app.invoke_select(0);
        settle(&self.app);
        self.finished();
        let steps = self.state.borrow().sidecars[0].history.len();
        self.app.invoke_light_auto();
        settle(&self.app);
        let st = self.state.borrow();
        assert_eq!(st.sidecars[0].history.len(), steps + 1, "Auto set a light");
        st.sidecars[0].current().light
    }

    /// The open frame's develop waited on until it is finished.
    fn finished(&self) {
        let until = Instant::now() + WAIT;
        loop {
            let said = self.hear(until);
            let generation = self.state.borrow().develop.generation;
            let finished = match &said {
                Outcome::Failed { message, .. } => panic!("{message}"),
                Outcome::Developed {
                    generation: g,
                    fills,
                    settles,
                    image,
                    ..
                } if *g == generation => {
                    assert_eq!(matches!(image, Developed::Texture(_)), self.on_gpu);
                    fills.pending.is_empty()
                        && !fills.highlight_pending
                        && fills.depth != DepthReport::Pending
                        && !settles
                }
                _ => false,
            };
            self.deliver(said);
            if finished {
                break;
            }
        }
    }

    fn deliver(&self, said: Outcome) {
        crate::panel::deliver::deliver(&self.app, said);
        settle(&self.app);
        crate::panel::startup::land_pending(&mut self.state.borrow_mut(), &self.app);
    }

    /// The button with both frames selected.
    fn press_both(&self) {
        self.state.borrow_mut().views.picked = vec![0, 1];
        self.app.invoke_light_auto();
        crate::rows::land_pending(&self.state, &self.app, &self.worker);
    }

    /// The row of the run under way.
    fn row(&self) -> Option<i32> {
        let st = self.state.borrow();
        st.work.jobs.running_of(crate::jobs::Kind::AutoLight)
    }

    fn run_over(&self) {
        let until = Instant::now() + WAIT;
        while self.row().is_some() {
            self.deliver(self.hear(until));
        }
    }

    fn edit(&self, c: usize) -> (Edit, Option<String>) {
        let st = self.state.borrow();
        let line = st.line(c).unwrap();
        let label = line.current_label().map(String::from);
        (line.current().clone(), label)
    }

    /// The light the worker reads for the frame never opened.
    fn job(&self, edit: &Edit, turn: u8) -> Light {
        self.worker.send(Job::AutoLight(Box::new(AutoLightJob {
            run: 7,
            frame: Key::file(self.files[1].clone()),
            edit: edit.clone(),
            turn,
            stop: Stop::new(),
        })));
        let until = Instant::now() + WAIT;
        loop {
            if let Outcome::AutoLight { run, frame, found } = self.hear(until) {
                assert_eq!((run, &frame.path), (7, &self.files[1]));
                return found.expect("a light").applied(&edit.light);
            }
        }
    }
}

fn sliders(l: &Light) -> [f32; 5] {
    let t = &l.tone;
    [l.exposure, t.highlights, t.shadows, t.whites, t.blacks]
}

fn apart(a: &Light, b: &Light) -> f32 {
    let (a, b) = (sliders(a), sliders(b));
    (0..5).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// A lens that darkens the corners by a lot.
fn profiles() -> greycard_lens::Database {
    let mut db = greycard_lens::Database::default();
    db.read_xml(
        r#"<lensdatabase version="2"><camera><maker>Greycard</maker><model>Test Body</model>
        <mount>Test</mount><cropfactor>1</cropfactor></camera>
        <lens><maker>Greycard</maker><model>Greycard 50mm f/2</model><mount>Test</mount>
        <cropfactor>1</cropfactor><calibration>
        <distortion model="poly3" focal="50" k1="0.05"/>
        <vignetting model="pa" focal="50" aperture="2" distance="10" k1="-0.6" k2="0.05" k3="0"/>
        </calibration></lens></lensdatabase>"#,
    )
    .unwrap();
    db
}

/// A device of the tests' own, none where there is no adapter; under
/// CI (GREYCARD_REQUIRE_GPU) a missing one fails the test.
fn gpu() -> Option<greycard_gpu::Context> {
    match greycard_gpu::Context::own() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "no device for Auto on several photos ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: no device for Auto on several photos ({e})");
            None
        }
    }
}

/// `edit` read both ways at `turn`, on the CPU and on the GPU: the same
/// light, the button's from each.
fn the_same_of(
    gpu: &greycard_gpu::Context,
    what: &str,
    write: Write,
    edit: &Edit,
    turn: u8,
) -> [Light; 2] {
    [false, true].map(|on_gpu| {
        let what = format!("auto-same-{what}-{turn}-{on_gpu}");
        let bench = Bench::new(&what, gpu, on_gpu, write);
        let button = bench.button(edit, turn);
        let job = bench.job(edit, turn);
        assert!(
            apart(&button, &job) <= APART,
            "{what}: {button:?} and {job:?}"
        );
        button
    })
}

fn the_same(gpu: &greycard_gpu::Context, what: &str, edit: &Edit, turn: u8) -> [Light; 2] {
    the_same_of(gpu, what, &plain, edit, turn)
}

/// The two read other lights, so a job that left out what is between
/// them would be seen.
fn matters(a: [Light; 2], b: [Light; 2]) {
    for (a, b) in a.iter().zip(&b) {
        assert!(apart(a, b) > 2.0 * APART, "{a:?} and {b:?}");
    }
}

/// Columns by turns light and dark: of one in two, Auto reads the light
/// ones or the dark ones by the turn.
#[test]
fn the_jobs_light_is_the_buttons_turned() {
    let Some(gpu) = gpu() else { return };
    let stripes = |x: usize, _: usize| if x.is_multiple_of(2) { 0.3 } else { 0.03 };
    let write = |path: &std::path::Path| {
        LinearDng::of("Greycard", "Test Body", &stripes).write(path, SIZE.0, SIZE.1);
    };
    let edit = Edit::default();
    matters(
        the_same_of(&gpu, "stripes", &write, &edit, 0),
        the_same_of(&gpu, "stripes", &write, &edit, 2),
    );
    the_same(&gpu, "turned", &edit, 1);
}

#[test]
fn the_jobs_light_is_the_buttons_under_a_film() {
    let Some(gpu) = gpu() else { return };
    let pack = greycard_engine::film::use_made_pack();
    let negative = greycard_engine::film::default_negative(&pack).unwrap();
    let paper = greycard_engine::film::default_paper(&pack, &negative).unwrap();
    let mut edit = Edit::default();
    edit.film.enabled = true;
    edit.film.negative = negative;
    edit.film.paper = paper;
    the_same(&gpu, "film", &edit, 0);
    edit.light.exposure = 0.7;
    the_same(&gpu, "film-exposed", &edit, 1);
}

/// With the global Clarity too, a stage past the fills that a device
/// keeps its picture before.
#[test]
fn the_jobs_light_is_the_buttons_with_a_fill() {
    let Some(gpu) = gpu() else { return };
    for clarity in [0.0, 0.3] {
        let mut plain = Edit::default();
        plain.detail.clarity = clarity;
        let mut edit = plain.clone();
        edit.retouch.enabled = true;
        edit.retouch.patches = vec![Patch {
            id: 1,
            method: greycard_edit::retouch::Method::Fill,
            points: vec![[0.5, 0.5]],
            radius: 0.2,
            ..Patch::default()
        }];
        matters(
            the_same(&gpu, &format!("fill-plain-{clarity}"), &plain, 0),
            the_same(&gpu, &format!("fill-{clarity}"), &edit, 0),
        );
    }
}

/// Points of light, which a deep blur spreads.
#[test]
fn the_jobs_light_is_the_buttons_with_lens_blur() {
    let Some(gpu) = gpu() else { return };
    let points = |x: usize, y: usize| if x % 16 < 4 && y % 16 < 4 { 0.8 } else { 0.02 };
    let write = |path: &std::path::Path| {
        LinearDng::of("Greycard", "Test Body", &points).write(path, SIZE.0, SIZE.1);
    };
    let mut edit = Edit::default();
    edit.lens_blur.enabled = true;
    edit.lens_blur.amount = 1.0;
    edit.lens_blur.focus = Some(1.0);
    edit.lens_blur.range = 0.0;
    matters(
        the_same_of(&gpu, "points", &write, &Edit::default(), 0),
        the_same_of(&gpu, "blur", &write, &edit, 0),
    );
}

#[test]
fn the_jobs_light_is_the_buttons_with_a_crop_and_a_lens_profile() {
    let Some(gpu) = gpu() else { return };
    let scene = |x: usize, y: usize| crate::testing::textured(x, y, SIZE.0);
    let write = |path: &std::path::Path| {
        let mut dng = LinearDng::of("Greycard", "Test Body", &scene);
        dng.lens = Some("Greycard 50mm f/2");
        dng.write(path, SIZE.0, SIZE.1);
    };
    let mut edit = Edit::default();
    edit.geometry.angle = 5.0;
    edit.geometry.crop = Some(greycard_edit::geometry::Crop {
        x: 0.5,
        y: 0.1,
        w: 0.4,
        h: 0.4,
    });
    let mut off = edit.clone();
    off.lens.profile = false;
    edit.lens.enabled = true;
    edit.lens.profile = true;
    edit.lens.vignetting = true;
    matters(
        the_same_of(&gpu, "no-profile", &write, &off, 0),
        the_same_of(&gpu, "profile", &write, &edit, 0),
    );
}

/// A merge of ours holds lights over white, which its headroom says.
#[test]
fn the_jobs_light_is_the_buttons_on_an_hdr_merge() {
    let Some(gpu) = gpu() else { return };
    // Lights far over the clip of one frame, in a dark scene.
    let scene = |x: usize, y: usize| match crate::testing::textured(x, y, SIZE.0) {
        v if v > 0.3 => 8.0 * v,
        v => 0.3 * v,
    };
    let write = |path: &std::path::Path| {
        let mut dng = LinearDng::of("Greycard", "Test Body", &scene);
        dng.merged = Some(8.0);
        dng.write(path, SIZE.0, SIZE.1);
    };
    let [job, _] = the_same_of(&gpu, "merge", &write, &Edit::default(), 0);
    assert!(job.exposure.abs() < 2.0, "not at the slider's end: {job:?}");
}

fn at_iso_200(path: &std::path::Path) {
    let scene = |x: usize, y: usize| crate::testing::textured(x, y, SIZE.0);
    let mut dng = LinearDng::of("Greycard", "Test Body", &scene);
    dng.iso = Some(200);
    dng.write(path, SIZE.0, SIZE.1);
}

/// Two raws never developed, one open: the light and the ISO's blend on
/// each, on the panel too, pressed with the open one's develop up, which
/// takes it at once, and before it is.
#[test]
fn fresh_raws_take_the_light_and_the_isos_blend() {
    let Some(gpu) = gpu() else { return };
    let blend = greycard_edit::Noise::blend_for_iso(Some(200));
    assert_ne!(blend, Edit::default().noise.learned_strength);
    for up in [true, false] {
        let bench = Bench::new(&format!("auto-fresh-{up}"), &gpu, false, &at_iso_200);
        bench.app.invoke_select(0);
        settle(&bench.app);
        if up {
            bench.finished();
        }
        bench.press_both();
        let auto = greycard_edit::history::AUTO_LIGHT;
        let at_once = bench.edit(0).1.as_deref() == Some(auto);
        assert_eq!(at_once, up, "the open frame's");
        bench.run_over();
        let [(open, said), (other, other_said)] = [0, 1].map(|c| bench.edit(c));
        assert_eq!(said.as_deref(), Some(auto), "up {up}");
        assert_eq!(other_said.as_deref(), Some(auto), "up {up}");
        assert!(apart(&open.light, &other.light) <= APART);
        assert_eq!(open.noise.learned_strength, blend, "up {up}");
        assert_eq!(other.noise.learned_strength, blend, "up {up}");
        assert_eq!(bench.app.get_denoise_learned_strength(), blend, "up {up}");
        assert_eq!(bench.state.borrow().develop.edit.noise, open.noise);
        // Undone, the start has the blend too.
        for c in [0, 1] {
            let st = bench.state.borrow();
            let first = &st.line(c).unwrap().history[0];
            assert_eq!(first.edit().noise.learned_strength, blend, "{c}, up {up}");
        }
    }
}

/// The row's Stop reaches the develop in hand on the worker, and the
/// models the run kept are let go: the next run's are made anew.
#[test]
fn a_stop_ends_the_develop_in_hand() {
    let Some(gpu) = gpu() else { return };
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
    static HELD: Mutex<Option<(Sender<()>, Receiver<()>)>> = Mutex::new(None);
    fn held(rgb: &greycard_ai::Rgb8) -> greycard_ai::depth::Raw {
        let (at, go) = HELD.lock().unwrap().take().expect("one depth");
        at.send(()).unwrap();
        go.recv_timeout(WAIT).expect("let go");
        depth(rgb)
    }
    let bench = Bench::new("auto-stop", &gpu, false, &plain);
    bench.app.invoke_select(0);
    settle(&bench.app);
    bench.finished();
    let mut edit = Edit::default();
    edit.lens_blur.enabled = true;
    bench.state.borrow_mut().sidecars[1].record(edit);
    let (at, reached) = std::sync::mpsc::channel();
    let (go, wait) = std::sync::mpsc::channel();
    *HELD.lock().unwrap() = Some((at, wait));
    bench.worker.depth_by_test(held);
    bench.press_both();
    reached.recv_timeout(WAIT).expect("the depth asked for");
    bench.app.invoke_job_stopped(bench.row().expect("its row"));
    go.send(()).unwrap();
    let until = Instant::now() + WAIT;
    let found = loop {
        if let Outcome::AutoLight { found, .. } = bench.hear(until) {
            break found;
        }
    };
    assert_eq!(found, Err(crate::worker::NoAutoLight::Stopped));

    static ANEW: AtomicBool = AtomicBool::new(false);
    fn anew(rgb: &greycard_ai::Rgb8) -> greycard_ai::depth::Raw {
        ANEW.store(true, Ordering::SeqCst);
        depth(rgb)
    }
    bench.worker.depth_by_test(anew);
    // Refused, as nothing is picked, once the worker has seen the run
    // is over.
    bench.worker.send(Job::Mask {
        key: (1, 0),
        shape: greycard_edit::mask::Shape::Object {
            picks: Vec::new(),
            boxes: Vec::new(),
        },
        model: None,
    });
    while !matches!(bench.hear(until), Outcome::MaskFailed { .. }) {}
    // Turned, its depth is not the one kept from the first run.
    bench.state.borrow_mut().sidecars[1].turn = 1;
    bench.press_both();
    bench.run_over();
    assert!(ANEW.load(Ordering::SeqCst));
}
