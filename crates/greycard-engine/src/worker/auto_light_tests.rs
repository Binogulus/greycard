//! Auto's light of a frame not open ([`Job::AutoLight`]) on the worker's
//! bad days: the card short of memory, a panic, a lost device. That its
//! values are the button's is shown with the window's own button, in
//! greycard-ui (`panel/viewport/auto_light_same.rs`).

use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::*;

const WAIT: Duration = Duration::from_secs(60);

type Said = (u64, Result<greycard_edit::auto::LightChanges, NoAutoLight>);

/// A worker, a frame of our own, and what it answers of it.
fn bench(what: &str) -> (Worker, crate::testing::Scratch, PathBuf, Receiver<Said>) {
    let dir = crate::testing::scratch_dir(what);
    let path = dir.join("a.dng");
    crate::testing::linear_dng(&path, 128, 96, "Test", "Cam");
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = Worker::new(move |o| {
        if let Outcome::AutoLight { run, found, .. } = o {
            let _ = tx.lock().unwrap().send((run, found));
        }
    });
    (worker, dir, path, rx)
}

fn job(run: u64, path: &std::path::Path, edit: &Edit) -> Job {
    Job::AutoLight(Box::new(AutoLightJob {
        run,
        frame: Frame::file(path.to_path_buf()),
        edit: edit.clone(),
        turn: 0,
        stop: greycard_core::stop::Stop::new(),
    }))
}

/// Short of the card for its removals, the frame is tried once more with
/// the card given back across the worker's models, as an export's is.
#[test]
fn a_frame_short_of_the_card_is_tried_again_with_it_given_back() {
    const GIB: u64 = 1 << 30;
    for (elsewhere, lands) in [(8 * GIB, true), (1, false)] {
        let (worker, dir, path, rx) = bench("auto-short");
        worker.fill_by_test(0.9);
        worker.free_by_test(GIB, 0, elsewhere);
        worker.send(job(1, &path, &super::tests::three_removes()));
        let (_, found) = rx.recv_timeout(WAIT).expect("an answer");
        assert_eq!(found.is_ok(), lands, "{found:?}");
        assert_eq!(worker.gave_back_by_test(), 1, "once");
        worker.stop();
        crate::testing::remove_dir_retry(&dir);
    }
}

/// A panic in a frame's develop is that frame's answer, and the next is
/// read as ever.
#[test]
fn a_panic_is_the_frames_answer_and_the_next_is_read() {
    fn broken(_: &greycard_ai::Rgb8) -> greycard_ai::depth::Raw {
        panic!("a test's depth");
    }
    let (worker, dir, path, rx) = bench("auto-panic");
    worker.depth_by_test(broken);
    let mut edit = Edit::default();
    edit.lens_blur.enabled = true;
    worker.send(job(1, &path, &edit));
    worker.send(job(2, &path, &Edit::default()));
    let (run, found) = rx.recv_timeout(WAIT).expect("an answer");
    let Err(NoAutoLight::Failed(why)) = found else {
        panic!("{found:?}");
    };
    assert_eq!(
        (run, why.as_str()),
        (1, "the worker panicked: a test's depth")
    );
    let (run, found) = rx.recv_timeout(WAIT).expect("the next");
    assert!(run == 2 && found.is_ok(), "{found:?}");
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}

/// A device lost in a frame's develop is lost to the open frame too,
/// whose picture on it is made again without it.
#[test]
fn a_device_lost_on_a_frame_has_the_open_one_made_again() {
    fn lost(_: &greycard_ai::Rgb8) -> greycard_ai::depth::Raw {
        panic!("a test's device is lost");
    }
    let Some(gpu) = greycard_gpu::Context::own().ok() else {
        super::tests::skipped("the device lost on a frame");
        return;
    };
    let dir = crate::testing::scratch_dir("auto-lost");
    let [open, other] = ["a.dng", "b.dng"].map(|n| dir.join(n));
    for path in [&open, &other] {
        crate::testing::linear_dng(path, 128, 96, "Test", "Cam");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let worker = Worker::new(move |o| {
        let said = match o {
            Outcome::Developed {
                image: Developed::Texture(_),
                ..
            } => "on the card",
            Outcome::Developed { .. } => "in memory",
            Outcome::AutoLight { found, .. } if found.is_ok() => "read",
            Outcome::AutoLight { .. } => "failed",
            _ => return,
        };
        let _ = tx.lock().unwrap().send(said);
    });
    worker.set_gpu(gpu.device(), gpu.queue());
    worker.send(super::tests::open_under(&open, Edit::default(), 1));
    let until = |want: &str| while rx.recv_timeout(WAIT).expect(want) != want {};
    until("on the card");
    worker.depth_by_test(lost);
    let mut edit = Edit::default();
    edit.lens_blur.enabled = true;
    worker.send(job(1, &other, &edit));
    until("failed");
    until("in memory");
    worker.send(job(2, &other, &Edit::default()));
    until("read");
    worker.stop();
    crate::testing::remove_dir_retry(&dir);
}

/// The points are read as the viewport's texture of half floats holds
/// them.
#[test]
fn the_points_are_half_floats() {
    let v = 0.100_03;
    let mut image = greycard_core::WorkingImage::new(64, 64);
    image.data.fill(v);
    let half = half::f16::from_f32(v).to_f32();
    assert_ne!(half, v);
    let points = super::export::points_drawn(&image, greycard_render::finish::Source::Display);
    assert!(!points.is_empty() && points.iter().all(|p| *p == [half; 3]));
}
