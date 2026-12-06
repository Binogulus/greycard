// SPDX-License-Identifier: GPL-3.0-or-later

//! libheif's C API, the part the HEIF read uses, declared by hand: its
//! types, and each function as a pointer the loader
//! ([`super::libheif`]) looks up by name in a library opened at run
//! time. Nothing here is linked.
//!
//! Every function is in libheif 1.12.0 ([`OLDEST`]) unless it sits in
//! [`Later`], which holds the few that came after and are used only
//! where the library has them. The layouts declared here are the ones
//! libheif has kept since its first releases: an error is two `int`s
//! and a string; a reader is version 1's five fields, which every later
//! version still reads first; an nclx profile is version 1's fields.
//!
//! The ownership rules, from libheif's headers:
//! - a context, an image handle, an image, and an nclx profile each
//!   come from one call and go back through its own free or release,
//!   once; a handle and an image keep their context alive inside
//!   libheif, so the order they go back in does not matter;
//! - a [`HeifError`]'s message belongs to libheif and lives only until
//!   the next call on the object that returned it: it is copied at
//!   once, never kept;
//! - a function that fills a buffer of ours (a profile, a metadata
//!   block, a list of IDs) writes exactly the size the matching size or
//!   count function gave, so the buffer is made that size first;
//! - a plane's pointer belongs to its image and is read only while the
//!   image is held.

use std::ffi::{c_char, c_int, c_void};

/// The oldest libheif whose API this file declares: Ubuntu 22.04's.
pub const OLDEST: (u32, u32, u32) = (1, 12, 0);

/// libheif's version number, `0xHHMMLL00`, as a triple.
pub fn version_of(number: u32) -> (u32, u32, u32) {
    (number >> 24, (number >> 16) & 0xFF, (number >> 8) & 0xFF)
}

/// What every fallible call returns: `code` 0 is success, and then
/// nothing else is read. `message` is libheif's, never NULL, and valid
/// only until the next call on the same object.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HeifError {
    pub code: c_int,
    pub subcode: c_int,
    pub message: *const c_char,
}

/// `heif_error_Ok`.
pub const OK: c_int = 0;

/// libheif's own objects, only ever behind a pointer.
#[repr(C)]
pub struct Context {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct ImageHandle {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Image {
    _opaque: [u8; 0],
}

/// An item's number within its file.
pub type ItemId = u32;
/// A property's number within its item.
pub type PropertyId = u32;

/// `heif_compression_HEVC`, the coding of a HEIC.
pub const COMPRESSION_HEVC: c_int = 1;
/// `heif_colorspace_RGB`.
pub const COLORSPACE_RGB: c_int = 1;
/// `heif_chroma_interleaved_RGB`: three bytes a pixel.
pub const CHROMA_RGB: c_int = 10;
/// `heif_chroma_interleaved_RRGGBB_LE`: three little-endian 16-bit
/// words a pixel, holding the file's depth (10 or 12 bits) unscaled.
pub const CHROMA_RRGGBB_LE: c_int = 14;
/// `heif_channel_interleaved`: the one plane of an interleaved image.
pub const CHANNEL_INTERLEAVED: c_int = 10;

/// `heif_color_profile_type_nclx`, four characters as a big-endian
/// number; an ICC profile is `prof` or `rICC`, read by its size alone.
pub const PROFILE_NCLX: c_int = i32::from_be_bytes(*b"nclx");

/// `heif_item_property_type_transform_rotation` and `_mirror`.
pub const PROPERTY_IROT: c_int = i32::from_be_bytes(*b"irot");
pub const PROPERTY_IMIR: c_int = i32::from_be_bytes(*b"imir");
/// `heif_transform_mirror_direction_vertical` ("flip image
/// vertically", top to bottom) and `_horizontal` (left to right).
pub const MIRROR_VERTICAL: c_int = 0;
pub const MIRROR_HORIZONTAL: c_int = 1;

/// An nclx color profile, version 1's fields: the code points of ITU-T
/// H.273. Allocated by libheif and freed by
/// [`Api::nclx_color_profile_free`].
#[repr(C)]
pub struct Nclx {
    pub version: u8,
    pub color_primaries: c_int,
    pub transfer_characteristics: c_int,
    pub matrix_coefficients: c_int,
    pub full_range_flag: u8,
    pub red: [f32; 2],
    pub green: [f32; 2],
    pub blue: [f32; 2],
    pub white: [f32; 2],
}

/// `heif_reader_grow_status`: the bytes asked for are there, or never
/// will be.
pub const GROW_SIZE_REACHED: c_int = 0;
pub const GROW_SIZE_BEYOND_EOF: c_int = 2;

/// A reader of a file of ours, version 1. libheif calls these on the
/// thread that called into it, with the `userdata` given beside the
/// reader, for as long as the context lives. `read` and `seek` return
/// 0 on success; `wait_for_file_size` a grow status.
#[repr(C)]
pub struct Reader {
    pub reader_api_version: c_int,
    pub get_position: unsafe extern "C" fn(userdata: *mut c_void) -> i64,
    pub read: unsafe extern "C" fn(data: *mut c_void, size: usize, userdata: *mut c_void) -> c_int,
    pub seek: unsafe extern "C" fn(position: i64, userdata: *mut c_void) -> c_int,
    pub wait_for_file_size: unsafe extern "C" fn(target_size: i64, userdata: *mut c_void) -> c_int,
}

/// `uint32_t heif_get_version_number(void)`: the library's version,
/// `0xHHMMLL00`, looked up before the rest so a library too old is said
/// to be that rather than short of a function.
pub const GET_VERSION_NUMBER: &str = "heif_get_version_number";
pub type GetVersionNumber = unsafe extern "C" fn() -> u32;

/// Where the loader finds a function by name: the library it opened,
/// or a test's table.
pub trait Symbols {
    /// The address of the function named (no NUL), if there is one.
    fn address(&self, name: &str) -> Option<*const c_void>;
}

/// Declares [`Api`] (every function required) or [`Later`] (each
/// optional), and the lookup that fills it. Each field is named for
/// its function less the `heif_` prefix.
macro_rules! table {
    (
        $(#[$meta:meta])* $vis:vis struct $table:ident ($wrap:ident) {
            $( $(#[$doc:meta])* $name:ident : fn($($arg:ident: $ty:ty),*) $(-> $ret:ty)?; )*
        }
    ) => {
        $(#[$meta])*
        #[allow(non_snake_case, reason = "each field is its C function's name")]
        #[derive(Clone, Copy)]
        $vis struct $table {
            $( $(#[$doc])* pub $name: $crate::picture::libheif_ffi::table!(
                @field $wrap unsafe extern "C" fn($($arg: $ty),*) $(-> $ret)?
            ), )*
        }

        impl $table {
            /// The functions' names, as the library exports them.
            #[cfg(test)]
            #[allow(dead_code, reason = "the loader's tests read some tables' only")]
            pub const NAMES: &'static [&'static str] = &[$(concat!("heif_", stringify!($name))),*];

            /// Every function, looked up in `symbols`.
            pub fn look_up(
                symbols: &dyn $crate::picture::libheif_ffi::Symbols,
            ) -> ::std::result::Result<Self, &'static str> {
                Ok(Self {
                    $( $name: {
                        let name = concat!("heif_", stringify!($name));
                        let found = symbols.address(name).filter(|p| !p.is_null());
                        // SAFETY: the symbol is libheif's function of
                        // this name, whose C signature is the one
                        // declared here; a data pointer and a function
                        // pointer are one size on every platform built.
                        let as_fn = |p: *const ::std::ffi::c_void| unsafe {
                            ::std::mem::transmute::<
                                *const ::std::ffi::c_void,
                                unsafe extern "C" fn($($ty),*) $(-> $ret)?,
                            >(p)
                        };
                        $crate::picture::libheif_ffi::table!(@take $wrap found, as_fn, name)
                    }, )*
                })
            }
        }
    };
    (@field Required $t:ty) => { $t };
    (@field Optional $t:ty) => { Option<$t> };
    (@take Required $found:ident, $as_fn:ident, $name:ident) => { $as_fn($found.ok_or($name)?) };
    (@take Optional $found:ident, $as_fn:ident, $name:ident) => {{ let _ = $name; $found.map($as_fn) }};
}

/// By path, for its own recursion and the tests' table of libheif's
/// encoder.
pub(super) use table;

table! {
    /// The functions the read cannot do without, all in [`OLDEST`].
    pub struct Api (Required) {
        /// Whether a decoder for the coding is registered (built in, or
        /// a plugin [`Later::init`] loaded): nonzero if so.
        have_decoder_for_format: fn(format: c_int) -> c_int;
        /// A new empty context, or NULL when out of memory; ours to
        /// [`Api::context_free`], once.
        context_alloc: fn() -> *mut Context;
        /// Frees a context and what it read. NULL is allowed.
        context_free: fn(ctx: *mut Context);
        /// Reads a file's structure (boxes, item list, properties,
        /// metadata) from memory that must outlive the context; no
        /// sample is decoded. `options` is NULL.
        context_read_from_memory_without_copy:
            fn(ctx: *mut Context, mem: *const c_void, size: usize, options: *const c_void) -> HeifError;
        /// The same through a [`Reader`] over a file: the structure is
        /// read and the coded data seeked past, so the samples are
        /// read only when decoded. `reader` and `userdata` must outlive
        /// the context. `options` is NULL.
        context_read_from_reader:
            fn(ctx: *mut Context, reader: *const Reader, userdata: *mut c_void, options: *const c_void) -> HeifError;
        /// The primary image's item number, into `id`.
        context_get_primary_image_ID: fn(ctx: *mut Context, id: *mut ItemId) -> HeifError;
        /// A handle on the primary image, into `handle`, ours to
        /// [`Api::image_handle_release`]; untouched on an error.
        context_get_primary_image_handle:
            fn(ctx: *mut Context, handle: *mut *mut ImageHandle) -> HeifError;
        /// Releases a handle. NULL is allowed.
        image_handle_release: fn(handle: *const ImageHandle);
        /// The image's size as the file declares it, with its rotation
        /// and crop applied: what a decode is expected to give, not a
        /// promise (the decoded plane's own size is read for that); 0
        /// when it will not say.
        image_handle_get_width: fn(handle: *const ImageHandle) -> c_int;
        image_handle_get_height: fn(handle: *const ImageHandle) -> c_int;
        /// The luma's bits a sample, or -1 when the file does not say.
        image_handle_get_luma_bits_per_pixel: fn(handle: *const ImageHandle) -> c_int;
        /// Which profile the image carries: an ICC one (`prof` or
        /// `rICC`), an nclx one ([`PROFILE_NCLX`]), or 0.
        image_handle_get_color_profile_type: fn(handle: *const ImageHandle) -> c_int;
        /// The ICC profile's length in bytes, 0 without one.
        image_handle_get_raw_color_profile_size: fn(handle: *const ImageHandle) -> usize;
        /// Writes the ICC profile, exactly the size above, into `out`.
        image_handle_get_raw_color_profile:
            fn(handle: *const ImageHandle, out: *mut c_void) -> HeifError;
        /// The nclx profile into `out`, ours to
        /// [`Api::nclx_color_profile_free`]; an error without one.
        image_handle_get_nclx_color_profile:
            fn(handle: *const ImageHandle, out: *mut *mut Nclx) -> HeifError;
        /// Frees an nclx profile. NULL is allowed.
        nclx_color_profile_free: fn(nclx: *mut Nclx);
        /// How many metadata blocks of a type (`"Exif"`) the image has.
        image_handle_get_number_of_metadata_blocks:
            fn(handle: *const ImageHandle, type_filter: *const c_char) -> c_int;
        /// Writes up to `count` of their IDs into `ids`; how many it
        /// wrote.
        image_handle_get_list_of_metadata_block_IDs:
            fn(handle: *const ImageHandle, type_filter: *const c_char, ids: *mut ItemId, count: c_int) -> c_int;
        /// A block's length in bytes; 0 when it cannot be read.
        image_handle_get_metadata_size: fn(handle: *const ImageHandle, id: ItemId) -> usize;
        /// Writes the block, exactly the size above, into `out`. An
        /// EXIF block starts with a 4-byte big-endian offset to its
        /// TIFF header.
        image_handle_get_metadata:
            fn(handle: *const ImageHandle, id: ItemId, out: *mut c_void) -> HeifError;
        /// How many thumbnails the image has.
        image_handle_get_number_of_thumbnails: fn(handle: *const ImageHandle) -> c_int;
        /// Writes up to `count` thumbnail IDs into `ids`; how many it
        /// wrote.
        image_handle_get_list_of_thumbnail_IDs:
            fn(handle: *const ImageHandle, ids: *mut ItemId, count: c_int) -> c_int;
        /// A handle on a thumbnail, into `out`, ours to release.
        image_handle_get_thumbnail:
            fn(handle: *const ImageHandle, id: ItemId, out: *mut *mut ImageHandle) -> HeifError;
        /// Decodes the image, its rotation, mirror, and crop applied,
        /// converted to the color space and chroma asked; into `out`,
        /// ours to [`Api::image_release`]. `options` NULL is libheif's
        /// defaults.
        decode_image: fn(
            handle: *const ImageHandle,
            out: *mut *mut Image,
            colorspace: c_int,
            chroma: c_int,
            options: *const c_void
        ) -> HeifError;
        /// Releases an image and its planes. NULL is allowed.
        image_release: fn(image: *const Image);
        /// A plane's size in pixels; -1 when the image has no such
        /// plane.
        image_get_width: fn(image: *const Image, channel: c_int) -> c_int;
        image_get_height: fn(image: *const Image, channel: c_int) -> c_int;
        /// A plane's samples' significant bits (10 for a 10-bit image
        /// in 16-bit words); -1 without the plane.
        image_get_bits_per_pixel_range: fn(image: *const Image, channel: c_int) -> c_int;
        /// A plane's first byte, its rows `stride` bytes apart; NULL
        /// without the plane. The image owns it.
        image_get_plane_readonly:
            fn(image: *const Image, channel: c_int, stride: *mut c_int) -> *const u8;
    }
}

table! {
    /// The functions that came after [`OLDEST`], each used only where
    /// the library has it.
    pub struct Later (Optional) {
        /// 1.13 on: loads the plugins in libheif's plugin directories, so
        /// a decoder built as one is registered. Called once, never
        /// paired with `heif_deinit`, which must not run at exit.
        /// `params` is NULL.
        init: fn(params: *const c_void) -> HeifError;
        /// The maximum image size, as an area of `maximum_width`
        /// squared from 1.19 on (a side before), checked as the file is
        /// read.
        context_set_maximum_image_size_limit: fn(ctx: *mut Context, maximum_width: c_int);
        /// After 1.17: an item's rotation, mirror, and crop properties in the
        /// order they apply, up to `count` into `out`; how many.
        item_get_transformation_properties:
            fn(ctx: *const Context, id: ItemId, out: *mut PropertyId, count: c_int) -> c_int;
        /// A property's type, [`PROPERTY_IROT`] or [`PROPERTY_IMIR`]
        /// among them.
        item_get_property_type: fn(ctx: *const Context, id: ItemId, property: PropertyId) -> c_int;
        /// A rotation's angle, counterclockwise in degrees; -1 on error.
        item_get_property_transform_rotation_ccw:
            fn(ctx: *const Context, id: ItemId, property: PropertyId) -> c_int;
        /// A mirror's direction, [`MIRROR_VERTICAL`] or
        /// [`MIRROR_HORIZONTAL`]; -1 on error.
        item_get_property_transform_mirror:
            fn(ctx: *const Context, id: ItemId, property: PropertyId) -> c_int;
    }
}

/// libheif's version as a number, for the comparisons.
pub fn number_of((major, minor, patch): (u32, u32, u32)) -> u32 {
    (major << 24) | (minor << 16) | (patch << 8)
}
