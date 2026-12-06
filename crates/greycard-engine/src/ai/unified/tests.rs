use super::*;
use crate::ai::test_support::{GIB, remove_patch};

/// ONNX Runtime's one WebGPU context as the give-back meets it, and
/// the sessions outside it: the WebGPU sessions open and what each
/// holds, the buffers those let go kept in the context's cache while
/// any other WebGPU session lives, every byte of it returned only
/// when the last goes; a session outside the context (Core ML's)
/// returns its own bytes when dropped, and nothing of the cache.
struct Context {
    open: Vec<(&'static str, u64, bool)>,
    cached: u64,
}

impl Context {
    /// The sessions whose name `going` picks dropped: the bytes the
    /// machine gets back.
    fn drop_where(&mut self, going: impl Fn(&str) -> bool) -> u64 {
        let (gone, kept): (Vec<_>, Vec<_>) = self.open.iter().partition(|(n, ..)| going(n));
        self.open = kept;
        let outside: u64 = gone
            .iter()
            .filter(|(.., web)| !web)
            .map(|(_, b, _)| b)
            .sum();
        self.cached += gone
            .iter()
            .filter(|(.., web)| *web)
            .map(|(_, b, _)| b)
            .sum::<u64>();
        if self.open.iter().any(|(.., web)| *web) {
            outside
        } else {
            outside + std::mem::take(&mut self.cached)
        }
    }
}

/// The remove's sessions on unified memory: on leaving a frame let
/// go where what they hold leaves its work short, kept where another
/// WebGPU session would keep their buffers anyway; over a round let
/// go on the system's pressure alone, the other WebGPU sessions with
/// them, never Core ML's. Each release chosen returns what the
/// removals held, in a context that keeps released buffers as ONNX
/// Runtime's does, and drops no session outside it.
#[test]
fn the_remove_lets_go_only_what_returns_memory() {
    use crate::memory::Beside;
    let held = 9 * GIB;
    let roomy = Beside {
        room: 12 * GIB,
        during: GIB,
        need: GIB,
        shelf: 0,
    };
    let short = Beside {
        room: 9 * GIB,
        ..roomy
    };
    let calm = Moment::RoundOver(Some(8 * GIB));
    let pressed = Moment::RoundOver(Some(GIB / 4));
    let unknown = Moment::RoundOver(None);
    let left = Moment::Left(None);
    assert_eq!(
        unified_release(left, roomy, held, true, true),
        Release::Keep
    );
    assert_eq!(
        unified_release(left, short, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(left, short, held, true, true),
        Release::Blocked
    );
    assert_eq!(
        unified_release(left, short, held, false, true),
        Release::Blocked
    );
    assert_eq!(
        unified_release(left, short, held, false, false),
        Release::Nothing
    );
    // A shelf that would cover the frame's work keeps them; pressure
    // lets them go whatever the room.
    let shelved = Beside {
        shelf: 2 * GIB,
        ..short
    };
    assert_eq!(
        unified_release(left, shelved, held, true, false),
        Release::Keep
    );
    let left_pressed = Moment::Left(Some(GIB));
    assert_eq!(
        unified_release(left_pressed, roomy, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(left_pressed, roomy, held, true, true),
        Release::RemoveAndWebGpu
    );
    for moment in [calm, unknown] {
        for beside in [roomy, short] {
            assert_eq!(
                unified_release(moment, beside, held, true, true),
                Release::Keep
            );
        }
    }
    assert_eq!(
        unified_release(pressed, roomy, held, true, false),
        Release::Remove
    );
    assert_eq!(
        unified_release(pressed, roomy, held, true, true),
        Release::RemoveAndWebGpu
    );
    assert_eq!(
        unified_release(pressed, roomy, held, false, true),
        Release::RemoveAndWebGpu
    );
    // On leaving, pressure is what the next frame's work wants and the
    // margin; at a round's end, with the frame that used them still
    // open, the margin alone: short of the frame's work but not of the
    // margin, they are kept (a 16 GB Mac's three single removals load
    // the UNet once).
    let need = roomy.need + PRESSURE_MARGIN;
    for (moment, release) in [
        (Moment::Left(Some(need)), Release::Keep),
        (Moment::Left(Some(need - 1)), Release::Remove),
        (Moment::RoundOver(Some(need - 1)), Release::Keep),
        (Moment::RoundOver(Some(PRESSURE_MARGIN)), Release::Keep),
        (
            Moment::RoundOver(Some(PRESSURE_MARGIN - 1)),
            Release::Remove,
        ),
    ] {
        assert_eq!(
            unified_release(moment, roomy, held, true, false),
            release,
            "{moment:?}"
        );
    }
    for moment in [left, calm, pressed] {
        for remove in [false, true] {
            for others in [false, true] {
                for core_ml in [false, true] {
                    let mut open = Vec::new();
                    // The remove's held UNet, or the buffers its
                    // sessions let go cached beside another.
                    let cached = if remove {
                        open.push(("unet", 5 * GIB, true));
                        4 * GIB
                    } else if others {
                        held
                    } else {
                        0
                    };
                    if others {
                        open.push(("lama", GIB, true));
                    }
                    if core_ml {
                        open.push(("denoiser on Core ML", GIB, false));
                    }
                    let mut context = Context { open, cached };
                    let release = unified_release(moment, short, held, remove, others);
                    let back = match release {
                        Release::Nothing | Release::Keep | Release::Blocked => 0,
                        Release::Remove => context.drop_where(|n| n == "unet"),
                        Release::RemoveAndWebGpu => {
                            context.drop_where(|n| n == "unet" || n == "lama")
                        }
                    };
                    let what = format!("{moment:?} {remove} {others} {core_ml}: {release:?}");
                    if matches!(release, Release::Remove | Release::RemoveAndWebGpu) {
                        assert!(back >= held, "{what}: {back}");
                    }
                    // Core ML's session is never let go.
                    assert_eq!(
                        context.open.iter().any(|(n, ..)| n.contains("Core ML")),
                        core_ml,
                        "{what}"
                    );
                }
            }
        }
    }
    // The remove's alone beside another WebGPU session gives nothing
    // back; beside a Core ML one, all of it.
    let mut beside = Context {
        open: vec![("unet", 5 * GIB, true), ("lama", GIB, true)],
        cached: 4 * GIB,
    };
    assert_eq!(beside.drop_where(|n| n == "unet"), 0);
    let mut apart = Context {
        open: vec![("unet", 5 * GIB, true), ("denoiser", GIB, false)],
        cached: 4 * GIB,
    };
    assert_eq!(apart.drop_where(|n| n == "unet"), 9 * GIB);
}

/// The give-back on unified memory: nothing off it (no room known),
/// after a round with no removal (LaMa's, or fills kept), or while
/// a merge runs; on leaving, the remove's let go where short and
/// they are the only WebGPU ones, kept beside another; over a round,
/// kept without pressure, and under it the remove's and the other
/// WebGPU sessions let go, a Core ML session kept.
#[test]
fn the_give_back_on_unified_memory() {
    use crate::memory::Beside;
    let short = Some(Beside {
        room: 4 * GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    let roomy = Some(Beside {
        room: 64 * GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    let calm = Moment::RoundOver(Some(16 * GIB));
    let pressed = Moment::RoundOver(Some(GIB / 4));
    let image = WorkingImage::new(200, 100);
    let unified = |freed: u64| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.freed_by_test = freed;
        ai.unet_by_test = Some((1024, 5 * GIB));
        ai
    };
    let made = |ai: &mut Ai, id| {
        let patch = remove_patch(id);
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(&patch, &region, &image).expect("made");
    };
    let mut ai = unified(0);
    made(&mut ai, 1);
    assert!(ai.removes_ran());
    assert!(!give_back_unified(&mut [&mut ai], None, Moment::Left(None)));
    assert!(ai.removes_ran() && ai.unet_by_test.is_some());
    let merge = MergeRunning::new();
    assert!(!give_back_unified(
        &mut [&mut ai],
        short,
        Moment::Left(None)
    ));
    drop(merge);
    assert!(ai.unet_by_test.is_some());
    // Kept with room, and over a round without pressure however short.
    assert!(!give_back_unified(
        &mut [&mut ai],
        roomy,
        Moment::Left(None)
    ));
    assert!(!give_back_unified(&mut [&mut ai], short, calm));
    assert!(ai.removes_ran() && ai.unet_by_test.is_some());
    // Left short, the only WebGPU session: it goes.
    assert!(give_back_unified(&mut [&mut ai], short, Moment::Left(None)));
    assert!(ai.unet_by_test.is_none() && ai.remove.is_none() && !ai.removes_ran());
    assert!(!give_back_unified(&mut [&mut ai], short, pressed));

    // Left short beside LaMa's WebGPU session: kept, as the drop
    // would give nothing back.
    let mut beside = unified(GIB);
    made(&mut beside, 2);
    assert!(!give_back_unified(
        &mut [&mut beside],
        short,
        Moment::Left(None)
    ));
    assert!(beside.unet_by_test.is_some() && beside.freed_by_test == GIB);
    // Under pressure the remove's and the WebGPU session go; the
    // Core ML session stays.
    beside.core_ml_by_test = true;
    let mut other = unified(0);
    other.unet_by_test = None;
    other.freed_by_test = GIB;
    assert!(give_back_unified(
        &mut [&mut beside, &mut other],
        roomy,
        pressed
    ));
    assert!(beside.unet_by_test.is_none() && beside.freed_by_test == 0);
    assert_eq!(other.freed_by_test, 0);
    assert!(beside.core_ml_by_test && beside.holds_sessions());
    assert!(!beside.holds_other_webgpu_sessions());

    // LaMa's fills are not the remove's: nothing is looked at.
    let mut lama = unified(GIB);
    let patch = Patch {
        remove: false,
        ..remove_patch(4)
    };
    let region = patch.region(image.width, image.height).unwrap();
    lama.fill(&patch, &region, &image).expect("made");
    assert!(!lama.removes_ran());
    assert!(!give_back_unified(&mut [&mut lama], short, pressed));
    assert!(lama.unet_by_test.is_some() && lama.freed_by_test == GIB);
}

/// A removal about to run has its remove fitted to the room at the
/// side it runs at, on a Mac's unified memory, and the shelf's bases let
/// go for exactly what the way fitted is still short of at that side's
/// peak; with room, none. LaMa's fill, a fill kept, a discrete card's
/// removal, and unified memory not Apple's fit nothing and let none go.
#[test]
fn a_removal_is_fitted_and_the_shelf_let_go_for_it() {
    use crate::memory::Beside;
    use greycard_ai::remove::{MAX, Machine, Remove, Way};
    let image = WorkingImage::new(200, 100);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let with = |unified: bool, apple: bool, beside: Beside| {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.remove = Some(Remove::for_test(
            Some(Machine {
                memory: Some(24 * GIB),
                unified: Some(unified),
                source: None,
            }),
            apple,
        ));
        ai.set_fill_room(Some(beside));
        let asked = asked.clone();
        ai.set_shelf_let_go(Some(Box::new(move |bytes| {
            asked.lock().unwrap().push(bytes);
            (1, bytes)
        })));
        ai
    };
    let fill = |ai: &mut Ai, patch: &Patch| {
        let region = patch.region(image.width, image.height).unwrap();
        ai.fill(patch, &region, &image).expect("made");
        ai.ran_at_by_test.last().expect("begun").1
    };
    let [_, whole, tiled, _] = Way::LADDER;
    let short = Beside {
        room: 5 * GIB,
        during: 2 * GIB,
        need: 4 * GIB,
        shelf: 0,
    };
    // Short: fitted to the UNet kept in tiles, and the shelf asked for
    // what it still lacks at the side it runs at: this window's is 512,
    // and asks less than a run at 1024 would.
    let mut ai = with(true, true, short);
    let side = fill(&mut ai, &remove_patch(1));
    assert_eq!(side, 512);
    assert_eq!(ai.ways_by_test, [tiled]);
    let lacks = tiled.peak(side) + 2 * GIB - 5 * GIB;
    assert_eq!(*asked.lock().unwrap(), [lacks]);
    assert!(lacks < tiled.peak(MAX) + 2 * GIB - 5 * GIB);
    // What it holds after is that run's.
    assert_eq!(ai.held_beside(true), tiled.peak(side));
    // Kept: nothing fitted, nothing let go.
    fill(&mut ai, &remove_patch(1));
    assert_eq!(ai.ways_by_test, [tiled]);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // LaMa's: neither.
    let lama = Patch {
        remove: false,
        ..remove_patch(2)
    };
    fill(&mut ai, &lama);
    assert_eq!(ai.ways_by_test, [tiled]);
    assert_eq!(asked.lock().unwrap().len(), 1);
    // With room: the machine's way, and the shelf kept.
    asked.lock().unwrap().clear();
    let roomy = Beside {
        room: 16 * GIB,
        ..short
    };
    let mut ai = with(true, true, roomy);
    fill(&mut ai, &remove_patch(3));
    assert_eq!(ai.ways_by_test, [whole]);
    assert!(asked.lock().unwrap().is_empty());
    // A shelf to let go: the machine's way kept, and the shelf asked
    // for what that way lacks.
    asked.lock().unwrap().clear();
    let shelved = Beside {
        shelf: 8 * GIB,
        ..short
    };
    let mut ai = with(true, true, shelved);
    let side = fill(&mut ai, &remove_patch(5));
    assert_eq!(ai.ways_by_test, [whole]);
    assert_eq!(
        *asked.lock().unwrap(),
        [whole.peak(side) + 2 * GIB - 5 * GIB]
    );
    asked.lock().unwrap().clear();
    // A discrete card's, and unified memory not Apple's (an integrated
    // GPU on Linux or Windows): its own way, nothing let go, and
    // nothing counted held, as master has it.
    for (unified, apple) in [(false, true), (true, false), (false, false)] {
        let mut card = with(unified, apple, short);
        let way = card.remove.as_ref().unwrap().way();
        fill(&mut card, &remove_patch(4));
        assert_eq!(card.ways_by_test, [way], "{unified} {apple}");
        assert!(asked.lock().unwrap().is_empty(), "{unified} {apple}");
        assert_eq!(card.held_beside(true), 0);
    }
}

/// A removal whose model will not load holds nothing: no removal is
/// counted run, nothing is counted held beside the editor, so the
/// prefetch is not starved, and the give-back has nothing to look at,
/// whatever other WebGPU session (LaMa's) is open. A remove loaded with
/// none run holds nothing either.
#[test]
fn a_removal_that_failed_to_load_holds_nothing() {
    use crate::memory::Beside;
    let image = WorkingImage::new(200, 100);
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::WebGpu, Provider::Cpu]);
    ai.fill_by_test = Some(-1.0);
    // LaMa's WebGPU session open.
    ai.freed_by_test = GIB;
    let patch = remove_patch(1);
    let region = patch.region(image.width, image.height).unwrap();
    assert!(ai.fill(&patch, &region, &image).is_err());
    assert!(!ai.removes_ran());
    assert_eq!(ai.held_beside(true), 0);
    let short = Some(Beside {
        room: GIB,
        during: GIB,
        need: 2 * GIB,
        shelf: 0,
    });
    assert!(!give_back_unified(
        &mut [&mut ai],
        short,
        Moment::Left(None)
    ));
    assert_eq!(ai.freed_by_test, GIB);
    // Counted run with no remove loaded: still nothing held.
    ai.set_removes_ran_by_test(true);
    assert_eq!(ai.held_beside(true), 0);
}
