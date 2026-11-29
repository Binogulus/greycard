//! A paste onto many frames in the grid, as the window and the
//! thumbnails' pool take it (§452).

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use greycard_edit::Edit;
use greycard_edit::preset::{Choice, Section};
use greycard_engine::testing::edited::{mean, scratch};

use crate::edited_pictures::BIG;
use crate::worker::{Outcome, Worker};

/// The window, its own worker with the pool's threads, and `n` PNGs
/// in a scratch folder, every frame at the default edit and its
/// camera's picture in hand; no frame open in the editor, as in the
/// grid, and the rows `0..=3` on screen, the rows near them `0..8`.
struct Grid {
    app: crate::App,
    state: Rc<crate::Shared>,
    worker: Rc<Worker>,
    rx: std::sync::mpsc::Receiver<Outcome>,
    dir: PathBuf,
    /// The frames whose edit's pictures the pool kept, by cell.
    kept: HashSet<usize>,
}

impl Grid {
    /// With `copies`, every frame the same picture (one content, as
    /// copies of a card or second links have it); else each its own.
    fn new(name: &str, n: usize, copies: bool) -> Self {
        let dir = scratch(name);
        let files: Vec<PathBuf> = (0..n)
            .map(|i| {
                let path = dir.join(format!("f{i:02}.png"));
                let blue = if copies { 50 } else { 40 + i as u8 };
                image::RgbImage::from_fn(300, 200, |x, y| {
                    image::Rgb([(30 + x / 6) as u8, (40 + y / 5) as u8, blue])
                })
                .save(&path)
                .unwrap();
                path
            })
            .collect();
        let app = crate::testing::window(n);
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = Rc::new(Worker::new(move |o| {
            let _ = tx.lock().unwrap().send(o);
        }));
        worker.set_thumb_cache(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        ));
        crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
        let state = crate::testing::state_with(&app, files, worker.clone());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            for s in &mut st.sidecars {
                s.record(Edit::for_picture());
            }
            crate::panel::browser::rebuild_browser(&mut st, &app);
            super::note_list(&st, &worker);
            worker.set_open_frame(None);
            // Every row near at first, so the camera's pictures are all
            // made, as a warm folder has them.
            crate::panel::browser::near_shown(&mut st, &worker, 0, n - 1);
            for i in 0..n {
                worker.send(crate::rows::thumb_job(&st, i));
            }
        }
        let mut grid = Self {
            app,
            state,
            worker,
            rx,
            dir,
            kept: HashSet::new(),
        };
        grid.pump(
            &|st| st.views.thumb_base.iter().all(Option::is_some),
            "the camera's pictures",
        );
        {
            let mut st = grid.state.borrow_mut();
            crate::panel::browser::near_shown(&mut st, &grid.worker, 0, 3);
        }
        grid
    }

    /// The window takes in what comes, as its event loop would, until
    /// `until` holds.
    fn pump(&mut self, until: &dyn Fn(&crate::State) -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !until(&self.state.borrow()) {
            assert!(Instant::now() < deadline, "waiting for {what}");
            self.take(Duration::from_millis(100));
        }
    }

    /// One outcome, if one comes within `wait`, taken in.
    fn take(&mut self, wait: Duration) -> bool {
        let Ok(outcome) = self.rx.recv_timeout(wait) else {
            return false;
        };
        if let Outcome::EditedKept { frame } = &outcome
            && let Some(c) = self.state.borrow().find_cell(frame)
        {
            self.kept.insert(c);
        }
        if matches!(
            outcome,
            Outcome::Thumbnail { .. }
                | Outcome::NoThumbnail { .. }
                | Outcome::Thumbnails(_)
                | Outcome::EditedKept { .. }
        ) {
            crate::panel::deliver::deliver(&self.app, outcome);
        }
        true
    }

    /// Everything that comes until nothing has for `quiet`.
    fn settle(&mut self, quiet: Duration) {
        while self.take(quiet) {}
    }

    /// The mean of the picture cell `c` holds.
    fn brightness(&self, c: usize) -> f64 {
        let st = self.state.borrow();
        let (_, _, rgb) = st.views.thumb_base[c].as_ref().expect("a picture held");
        mean(rgb)
    }

    /// Frame 0 brightened a stop, copied, and pasted onto `targets`.
    fn paste_bright_onto(&self, targets: &[usize]) {
        let mut st = self.state.borrow_mut();
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        st.sidecars[0].record(bright);
        crate::panel::sync::copy_settings_of(&mut st, &self.app, 0);
        assert_eq!(
            st.sheets.clipboard.as_ref().map(|c| c.edit.light.exposure),
            Some(1.0),
            "the copy is frame 0's"
        );
        let synced = crate::panel::sync::paste_onto(
            &mut st,
            &self.app,
            &self.worker,
            targets,
            &Choice::whole(&[Section::Light]),
            &[],
            |_, _| None,
        );
        assert_eq!(synced.moved, targets, "every target moved");
    }

    fn end(self) {
        crate::WORKER.with(|w| *w.borrow_mut() = None);
        crate::STATE.with(|s| *s.borrow_mut() = None);
        self.worker.stop();
        crate::testing::remove_scratch(self.state, &self.dir);
    }
}

/// A paste over 39 of 40 frames in the grid, none of them open, rows
/// `0..=3` on screen: the frames on and near them are made again from
/// the paste without being opened, and the far ones wait for a scroll,
/// a far one made once one brings it near.
fn a_paste_remakes_the_near_frames(name: &str, copies: bool) {
    const N: usize = 40;
    let mut grid = Grid::new(name, N, copies);
    let camera: Vec<f64> = (0..N).map(|c| grid.brightness(c)).collect();
    let brighter = |st: &crate::State, c: usize| {
        st.views.thumb_base[c]
            .as_ref()
            .is_some_and(|(_, _, rgb)| mean(rgb) > camera[c] + 20.0)
    };
    let targets: Vec<usize> = (1..N).collect();
    grid.paste_bright_onto(&targets);
    // The rows near those on screen are 0..8.
    let near: Vec<usize> = (1..8).collect();
    grid.pump(
        &|st| near.iter().all(|&c| brighter(st, c)),
        "the near frames' pictures from the paste",
    );
    grid.settle(Duration::from_millis(1500));
    for &c in &near {
        assert!(grid.kept.contains(&c), "frame {c}: the pool said it kept");
    }
    let far: Vec<usize> = grid.kept.iter().copied().filter(|&c| c >= 8).collect();
    assert!(far.is_empty(), "far frames waited for a scroll: {far:?}");
    assert!(
        (grid.brightness(30) - camera[30]).abs() < 1.0,
        "the camera's"
    );
    // Scrolled to it: made.
    {
        let mut st = grid.state.borrow_mut();
        crate::panel::browser::near_shown(&mut st, &grid.worker, 28, 31);
    }
    grid.pump(&|st| brighter(st, 30), "the far frame once near");
    grid.end();
}

/// The check the roadmap asked for first (§452), on frames each of its
/// own content: it held before the change beside it.
#[test]
fn a_paste_in_the_grid_remakes_the_frames_near_the_screen_unopened() {
    a_paste_remakes_the_near_frames("paste-near", false);
}

/// The same over copies of one picture, whose edit's pictures are kept
/// by their content: the first making had the others find the picture
/// in hand and give up, and only its own cell heard of the pictures,
/// so the rest stayed on the camera's until each was opened.
#[test]
fn a_paste_onto_copies_of_one_picture_remakes_each_near_one() {
    a_paste_remakes_the_near_frames("paste-copies", true);
}
