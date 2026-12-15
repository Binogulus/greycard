//! A sibling renderer: a second picture on the same device, drawn with
//! its own source, and the first renderer's left as it was.

use super::*;
use crate::testing::{device, flat};
use greycard_core::image::WorkingImage;

const SIZE: (u32, u32) = (32, 16);

/// A picture of one grey, `level` in each channel.
fn picture(level: f32) -> Halves {
    let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
    let data = flat(w, h, [level; 3]).into_iter().flatten().collect();
    Halves::from_image(
        &WorkingImage::from_data(w, h, data).expect("its size"),
        None,
    )
}

/// All of the picture, one to one.
fn whole() -> View {
    let (w, h) = (SIZE.0 as f32, SIZE.1 as f32);
    View {
        center: (w / 2.0, h / 2.0),
        plane: (w, h),
        frame_size: (w, h),
        zoom: 1.0,
        ..View::blank()
    }
}

fn drawn(renderer: &mut Renderer) -> image::RgbaImage {
    renderer.redraw = true;
    let (target, _) = renderer.render(SIZE.0, SIZE.1, &whole());
    renderer.read_back(&target).expect("read back")
}

/// The sibling draws the picture it was given, and the first renderer
/// draws its own after, to the byte as before.
#[test]
fn a_sibling_draws_its_own_picture_and_leaves_the_first_alone() {
    let Some((device, queue)) = device("a sibling renderer") else {
        return;
    };
    let mut first = Renderer::new(&device, &queue);
    first.upload(&picture(0.02));
    let before = drawn(&mut first);
    let mut sibling = first.sibling();
    sibling.upload(&picture(0.4));
    let theirs = drawn(&mut sibling);
    let after = drawn(&mut first);
    assert_eq!(before, after, "the first renderer's picture");
    let (x, y) = (SIZE.0 / 2, SIZE.1 / 2);
    assert!(
        theirs.get_pixel(x, y)[1] > before.get_pixel(x, y)[1] + 40,
        "the sibling's own: {:?} against {:?}",
        theirs.get_pixel(x, y),
        before.get_pixel(x, y)
    );
}
