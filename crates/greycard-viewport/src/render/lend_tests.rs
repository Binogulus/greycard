//! The picture lent to the card for a model's run: what the card gets
//! back, the stand-in drawn meanwhile with every control live, nothing
//! the picture's size going up while lent, and the same picture after.

use super::tests::local_of;
use super::*;
use crate::testing::device;
use greycard_core::image::WorkingImage;
use greycard_edit::mask::{Mode, Shape};

/// A smooth picture wider than the stand-in's side, so its stand-in is
/// two times smaller each way and drawn all but as it is.
fn wide() -> WorkingImage {
    let (w, h) = (STAND_IN_SIDE as usize + 40, 48usize);
    let data = (0..w * h)
        .flat_map(|i| {
            let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
            [0.05 + 0.6 * x, 0.1 + 0.3 * y, 0.4 - 0.3 * x]
        })
        .collect();
    WorkingImage {
        width: w,
        height: h,
        data,
    }
}

/// A view of all of `w` by `h` into a target of `tw` by `th`, with an
/// adjustment whose range mask reads the range masks' picture.
fn view_of((w, h): (u32, u32), (tw, th): (u32, u32)) -> View {
    let mut view = View::blank();
    view.center = (w as f32 / 2.0, h as f32 / 2.0);
    view.plane = (w as f32, h as f32);
    view.frame_size = (w as f32, h as f32);
    view.zoom = tw as f32 / w as f32;
    let _ = th;
    view.locals = vec![local_of(vec![(Shape::LUMINANCE, Mode::Add)])];
    view
}

/// The mean difference of two read backs, in eight-bit steps.
fn apart(a: &image::RgbaImage, b: &image::RgbaImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let sum: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.as_raw().len() as f64
}

/// Lent, the developed picture goes to memory and the card gets back
/// all but its stand-in, the range masks' picture with it; the stand-in
/// is drawn meanwhile, anew at every view (a zoom, a resize, after the
/// culling loupe drew into the same target), all but the picture, and
/// the range masks' picture goes up reduced alike. Taken back, the next
/// frame is the picture's to the byte.
#[test]
fn a_lent_picture_draws_its_stand_in_and_comes_back_as_it_was() {
    let Some((device, queue)) = device("the lent picture") else {
        return;
    };
    let image = wide();
    let size = (image.width as u32, image.height as u32);
    let target = (size.0 / 4, size.1 / 4);
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    let planes = greycard_render::detail::DetailPlanes::with_sample(
        None,
        Some(Arc::new(image.clone())),
        1.0,
    );
    renderer.set_detail(planes.as_ref());
    let view = view_of(size, target);
    let (drawn, drew) = renderer.render(target.0, target.1, &view);
    assert!(drew);
    let before = renderer.read_back(&drawn).expect("read back");
    let sample = |r: &Renderer| (r.sample.width(), r.sample.height());
    assert_eq!(sample(&renderer), size);

    let freed = renderer.lend();
    let small = reduce::reduced_size(size.0, size.1, 2);
    let net = (u64::from(size.0) * u64::from(size.1) - u64::from(small.0) * u64::from(small.1)) * 8;
    assert_eq!(
        freed,
        vec![
            ("the developed picture", net),
            ("the range masks' picture", net)
        ]
    );
    assert!(renderer.lent() && renderer.developed().is_none());
    assert_eq!(renderer.developed_size(), None);
    assert!(renderer.lend().is_empty(), "lent already");
    let source = renderer.source.as_ref().expect("the stand-in");
    assert_eq!((source.width(), source.height()), small);
    // Drawn anew, the stand-in all but the picture, and the range
    // masks' picture up again at the stand-in's size.
    let (drawn, drew) = renderer.render(target.0, target.1, &view);
    assert!(drew, "drawn while lent");
    let standing = renderer.read_back(&drawn).expect("read back");
    assert!(
        apart(&standing, &before) < 1.5,
        "{}",
        apart(&standing, &before)
    );
    assert_eq!(sample(&renderer), small, "reduced alike");
    // A zoom: drawn.
    let mut zoomed = view.clone();
    zoomed.zoom *= 2.0;
    assert!(renderer.render(target.0, target.1, &zoomed).1);
    // A resize: drawn at the new size, not the old target stretched.
    let (resized, drew) = renderer.render(target.0 / 2, target.1 / 2, &view);
    assert!(drew);
    assert_eq!(
        (resized.width(), resized.height()),
        (target.0 / 2, target.1 / 2)
    );
    // The culling loupe into the same target, then the develop view:
    // the stand-in, not the loupe's picture.
    let grey = renderer.encoded_texture(4, 4, &[200; 64]);
    let tiles = [Tile {
        texture: &grey,
        full: (4, 4),
        view: View::blank(),
        rect: (0, 0, target.0, target.1),
    }];
    renderer.render_encoded(target.0, target.1, [0.0; 3], &tiles, None);
    let (drawn, drew) = renderer.render(target.0, target.1, &view);
    assert!(drew, "drawn again after the loupe");
    let after_loupe = renderer.read_back(&drawn).expect("read back");
    assert_eq!(after_loupe, standing);

    assert!(renderer.take_back(planes.as_ref()));
    assert!(!renderer.lent());
    assert_eq!(
        renderer.developed().map(|t| (t.width(), t.height())),
        Some(size)
    );
    let (drawn, drew) = renderer.render(target.0, target.1, &view);
    assert!(drew, "drawn anew once taken back");
    assert_eq!(renderer.read_back(&drawn).expect("read back"), before);
    assert_eq!(sample(&renderer), size);
    assert!(!renderer.take_back(planes.as_ref()), "nothing lent");
}

/// A picture landing while lent, uploaded or a texture already up,
/// goes to memory, the card none the fuller: its stand-in is drawn, and
/// it is what goes up when taken back. A newer one about to land over
/// it is not put up at all.
#[test]
fn a_picture_landing_while_lent_waits_in_memory() {
    let Some((device, queue)) = device("a picture landing while lent") else {
        return;
    };
    let image = wide();
    let size = (image.width as u32, image.height as u32);
    let target = (size.0 / 4, size.1 / 4);
    let view = {
        let mut v = view_of(size, target);
        v.locals.clear();
        v
    };
    let mut darker = image.clone();
    darker.data.iter_mut().for_each(|v| *v *= 0.5);
    // What the darker one draws, up as it is.
    let mut fresh = Renderer::new(&device, &queue);
    fresh.upload(&Halves::from_image(&darker, None));
    let (drawn, _) = fresh.render(target.0, target.1, &view);
    let want = fresh.read_back(&drawn).expect("read back");
    let small = reduce::reduced_size(size.0, size.1, 2);
    let source = |r: &Renderer| {
        let s = r.source.as_ref().expect("a source");
        (s.width(), s.height())
    };

    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    assert!(!renderer.lend().is_empty());
    let landing = Arc::new(Halves::from_image(&darker, None));
    renderer.upload_shared(&landing);
    assert_eq!(Arc::strong_count(&landing), 2, "kept, not copied");
    assert!(renderer.lent() && renderer.developed().is_none());
    assert_eq!(source(&renderer), small, "its stand-in, not the picture");
    assert!(renderer.take_back(None));
    let (drawn, _) = renderer.render(target.0, target.1, &view);
    assert_eq!(renderer.read_back(&drawn).expect("read back"), want);

    // A texture already up, landing while lent.
    let texture = fresh.developed().cloned().expect("up");
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    assert!(!renderer.lend().is_empty());
    renderer.set_source(texture.clone());
    assert!(renderer.lent());
    assert_eq!(source(&renderer), small);
    assert!(renderer.take_back(None));
    assert_ne!(renderer.developed(), Some(&texture), "a texture of its own");
    let (drawn, _) = renderer.render(target.0, target.1, &view);
    assert_eq!(renderer.read_back(&drawn).expect("read back"), want);

    // A newer one about to land: nothing put up.
    let mut renderer = Renderer::new(&device, &queue);
    renderer.upload(&Halves::from_image(&image, None));
    assert!(!renderer.lend().is_empty());
    assert!(renderer.take_back_replaced());
    assert!(!renderer.lent());
    assert_eq!(source(&renderer), small, "the stand-in until it lands");
    renderer.set_source(texture.clone());
    assert_eq!(renderer.developed(), Some(&texture));
}

/// The masks' planes and the range sample go up reduced with the
/// stand-in; once the lend is over with a newer picture landing, or
/// with a landing texture that could not be read back, the same planes
/// go up again at the picture's own size.
#[test]
fn the_planes_go_up_whole_again_after_a_lend() {
    let Some((device, queue)) = device("the planes after a lend") else {
        return;
    };
    let image = wide();
    let size = (image.width as u32, image.height as u32);
    let (w, h) = (image.width, image.height);
    let small = reduce::reduced_size(size.0, size.1, 2);
    let target = (size.0 / 4, size.1 / 4);
    let view = view_of(size, target);
    let mut planes = super::tests::parity_planes(w, h);
    planes.sharpen = Some(greycard_render::detail::sharpen_delta(&vec![0.1; w * h]));
    planes.sample = Some(Arc::new(image.clone()));
    let planes = Some(Arc::new(planes));
    let sizes = |r: &mut Renderer| {
        r.render(target.0, target.1, &view);
        [
            (r.detail.width(), r.detail.height()),
            (r.sharpen.width(), r.sharpen.height()),
            (r.sample.width(), r.sample.height()),
        ]
    };
    let texture = {
        let mut up = Renderer::new(&device, &queue);
        up.upload(&Halves::from_image(&image, None));
        up.developed().cloned().expect("up")
    };
    let other = device.create_texture(&gpu::TextureDescriptor {
        label: Some("another format"),
        size: gpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        format: gpu::TextureFormat::Rgba8Unorm,
        usage: gpu::TextureUsages::TEXTURE_BINDING | gpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    for read_back_fails in [false, true] {
        let mut renderer = Renderer::new(&device, &queue);
        renderer.upload(&Halves::from_image(&image, None));
        renderer.set_detail(planes.as_ref());
        assert_eq!(sizes(&mut renderer), [size; 3]);
        assert!(!renderer.lend().is_empty());
        renderer.set_detail(planes.as_ref());
        assert_eq!(
            sizes(&mut renderer),
            [small; 3],
            "reduced with the stand-in"
        );
        if read_back_fails {
            renderer.set_source(other.clone());
            assert!(!renderer.lent(), "shown as it is");
        } else {
            assert!(renderer.take_back_replaced());
            renderer.set_source(texture.clone());
        }
        renderer.set_detail(planes.as_ref());
        assert_eq!(
            sizes(&mut renderer),
            [size; 3],
            "whole again, read back failing: {read_back_fails}"
        );
    }
}

/// Nothing is lent with no developed picture up, or one no larger than
/// its stand-in would be.
#[test]
fn nothing_is_lent_that_gives_the_card_nothing() {
    let Some((device, queue)) = device("nothing to lend") else {
        return;
    };
    let mut renderer = Renderer::new(&device, &queue);
    assert!(renderer.lend().is_empty());
    assert!(!renderer.lent());
    renderer.upload(&Halves::from_image(&super::tests::field(), None));
    assert!(renderer.lend().is_empty(), "already as small as a stand-in");
    assert!(!renderer.lent());
}
