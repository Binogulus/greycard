//! Test helpers more than one of `ai`'s files' tests use.

use super::*;

pub(super) fn patch_at(id: u64, x: f32, seed: u32) -> Patch {
    Patch {
        id,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[x, 0.25]],
        radius: 0.05,
        seed,
        ..Default::default()
    }
}

pub(super) const GIB: u64 = 1 << 30;
