//! Export: the finished picture in a chosen format, size and color
//! space, with the profile that says which. The desktop's file
//! chooser for where it goes is the window's, in `chooser`.

mod file;
pub mod file_profile;
mod format;
pub mod jxl;
mod landing;
mod output;
mod rendering;
mod resize;
mod sample;
mod settings;
mod space;

pub use file::{Origin, SOFTWARE, WEBP_MAX_SIDE, encode, said_of, write};
pub use file_profile::{FileProfile, Refused};
pub use format::Format;
pub use landing::{Onto, land};
pub use output::{Output, file_key, key_of_file};
pub use rendering::{
    Pixels, Rendered, Scene, border, mark, reads_guide, render, render_framed, scene_framed,
};
pub use resize::{fit, fit_exact, fit_exact_plane, reduced_frame};
pub(crate) use sample::luma;
pub use sample::{DITHER_JPEG_QUALITY, dithered};
pub use settings::{
    CUSTOM, Enlarge, FULL, MIN_EDGE, Metadata, SIZES, Settings, Sharpen, long_edge, parse_edge,
};
use space::PCS_D50;
pub use space::{ADOBE_RGB_GAMMA, PROPHOTO_GAMMA, Space};

pub use greycard_core::exif::Rights;

// What the test modules read through `use super::*`.
#[cfg(test)]
pub(crate) use resize::fit_size;
#[cfg(test)]
use {
    self::rendering::finish_framed,
    crate::border::Border,
    crate::finish,
    crate::watermark::Mark,
    greycard_core::RgbSpace,
    greycard_core::color::{CAT, WORKING_SPACE},
    greycard_core::decode::RawMetadata,
    greycard_core::exif,
    greycard_core::image::WorkingImage,
    std::path::Path,
};

/// What an export does when a file of that name is already there,
/// and what it decided ([`greycard_core::output::Resolved`]). The
/// engine holds them, since the command line writes files too and the
/// policy is one thing, not two.
pub use greycard_core::output::OnExists;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod dither_tests;
#[cfg(test)]
mod file_profile_tests;
#[cfg(test)]
mod grain_tests;
#[cfg(test)]
mod grey_tests;
#[cfg(test)]
mod jxl_tests;
#[cfg(test)]
mod output_sharpen_tests;
#[cfg(test)]
mod past_edge_tests;
#[cfg(test)]
mod prophoto_tests;
#[cfg(test)]
mod resolution_tests;
#[cfg(test)]
mod tiff8_tests;
#[cfg(test)]
mod vignette_tests;
