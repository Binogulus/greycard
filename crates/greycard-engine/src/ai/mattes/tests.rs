use super::*;

/// Logits for a picture of a sky over a sea, a query each, as the
/// model gives them: the sky 99.9 percent sure over the top 40
/// rows of the 160, the sea 95 percent over the rest.
fn sky_over_sea() -> sky::Logits {
    let (q, c, side) = (sky::QUERIES, sky::CLASSES, sky::MASK_SIDE);
    let mut class = vec![0.0f32; q * c];
    for i in 0..q {
        class[i * c + c - 1] = 20.0;
    }
    let mut masks = vec![-10.0f32; q * side * side];
    for (i, (label, p, rows)) in [
        (sky::SKY_CLASS as usize, 0.999f32, 0..40),
        (103, 0.95, 40..160),
    ]
    .into_iter()
    .enumerate()
    {
        class[i * c..(i + 1) * c].fill(0.0);
        class[i * c + label] = (p * 133.0 / (1.0 - p)).ln();
        for y in rows {
            masks[i * side * side + y * side..i * side * side + (y + 1) * side].fill(10.0);
        }
    }
    sky::Logits { class, masks }
}

/// The Landscape button and the shapes it makes read the scene kept
/// for the develop: with one there, the button's offer, a Water
/// shape and a Building the gate refuses all come without a model
/// (none is in this store to load), and the refused one is empty
/// and says so, from the memory cache too.
#[test]
fn the_button_and_its_shapes_read_the_kept_scene() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-landscape-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    crate::testing::remove_dir_retry(&dir);
    let mut ai = Ai::for_test(Store::at(dir.join("models")), vec![Provider::Cpu]);
    ai.file = Some(PathBuf::from("coast.CR3"));
    ai.print = Print::test(1);
    let (w, h) = (64usize, 64usize);
    let mut image = WorkingImage::new(w, h);
    for (i, p) in image
        .data
        .as_chunks_mut::<{ WorkingImage::CHANNELS }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let sea = i / w >= h / 4;
        p.copy_from_slice(if sea {
            &[0.02, 0.06, 0.12]
        } else {
            &[0.3, 0.45, 0.8]
        });
    }
    let edit = Edit::default();
    let kind = greycard_render::finish::Source::SCENE;
    ai.preview_of(1, &image, &edit, kind);
    let (pw, ph) = {
        let p = &ai.preview.as_ref().unwrap().1;
        (p.width, p.height)
    };
    let scene = Scene::label(&sky_over_sea(), (640, 640), pw, ph);
    ai.scene = Some((1, scene, Provider::Cpu));
    let (offers, provider, _) = ai.landscape(1, &image, &edit, kind).expect("the offer");
    assert_eq!(provider, Provider::Cpu);
    let kinds: Vec<_> = offers.iter().map(|o| o.kind).collect();
    assert_eq!(
        kinds,
        [
            landscape::Kind::Group(landscape::Group::Water),
            landscape::Kind::Sky
        ]
    );
    let water = Shape::of_kind("Water");
    let made = ai
        .raster(
            Base::stamped(1),
            &image,
            &edit,
            kind,
            0,
            (1, 0),
            &water,
            None,
        )
        .expect("the water");
    assert!(made.note.is_none());
    let data = made.raster.data();
    let height = data.len() / RASTER_WIDTH;
    let at = |y: usize| data[y * RASTER_WIDTH + RASTER_WIDTH / 2];
    assert!(at(height * 7 / 8) > 240 && at(height / 16) < 15);
    let building = Shape::of_kind("Building");
    for _ in 0..2 {
        let made = ai
            .raster(
                Base::stamped(1),
                &image,
                &edit,
                kind,
                0,
                (1, 1),
                &building,
                None,
            )
            .expect("an empty building");
        assert!(made.raster.data().iter().all(|&v| v == 0));
        assert_eq!(made.note.as_deref(), Some("no building found in coast.CR3"));
    }
    assert_eq!(ai.scene_runs, 0, "nothing ran the model");
    // A Sky with no picks after a Foliage's cut is that cut, not
    // a sky made again; one with picks is made.
    let height = RASTER_WIDTH; // the picture is square
    let marked = greycard_ai::Mask::new(RASTER_WIDTH, height, vec![0.5; RASTER_WIDTH * height]);
    ai.sky_cut = Some(((1, (RASTER_WIDTH, height)), Some(marked), None));
    let sky = Shape::Sky { picks: Vec::new() };
    let made = ai
        .raster(Base::stamped(1), &image, &edit, kind, 0, (2, 0), &sky, None)
        .expect("the kept sky");
    assert!(
        made.raster.data().iter().all(|&v| v == 128),
        "the cut, read back"
    );
    let picked = Shape::Sky {
        picks: vec![greycard_edit::mask::Pick {
            pos: [0.5, 0.1],
            positive: false,
        }],
    };
    let made = ai
        .raster(
            Base::stamped(1),
            &image,
            &edit,
            kind,
            0,
            (2, 1),
            &picked,
            None,
        )
        .expect("a sky with a pick");
    assert!(
        made.raster.data().iter().any(|&v| v != 128),
        "made, not the cut"
    );
    crate::testing::remove_dir_retry(&dir);
}

/// Each group has its own slot in the disk cache, and none is a
/// sky's.
#[test]
fn a_landscape_raster_is_cached_by_its_group() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/test-scratch/greycard-ai-landscape-cache-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let mut ai = Ai::new();
    ai.set_store_by_test(Store::at(dir.join("models")));
    ai.file = Some(PathBuf::from("coast.CR3"));
    ai.print = Print::test(1);
    let mut slots: Vec<PathBuf> = ["Water", "Foliage", "Mountain", "Building", "Sky"]
        .into_iter()
        .map(|k| ai.cached_path(&Shape::of_kind(k), None, 0).expect("a slot"))
        .collect();
    slots.sort();
    slots.dedup();
    assert_eq!(slots.len(), 5);
}
