//! The formats a picture is exported in.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// 8-bit, lossy, with a quality.
    Jpeg,
    /// 8-bit, lossless.
    Png,
    /// 16-bit, lossless.
    Tiff,
    /// 8-bit, lossless: the 16-bit TIFF's file but for the samples'
    /// size, dithered as a PNG is.
    Tiff8,
    /// 8-bit, lossless; WebP's lossy mode is libwebp's, a C library,
    /// and not here.
    WebP,
    /// 16-bit, lossy with a quality, and lossless at the quality's top
    /// ([`jxl::distance`](super::jxl::distance)).
    JpegXl,
}

impl Format {
    pub const ALL: [Format; 6] = [
        Format::Jpeg,
        Format::Png,
        Format::Tiff8,
        Format::Tiff,
        Format::WebP,
        Format::JpegXl,
    ];

    /// The name the panel shows.
    pub fn name(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::Tiff => "TIFF 16-bit",
            Format::Tiff8 => "TIFF 8-bit",
            Format::WebP => "WebP",
            Format::JpegXl => "JPEG XL",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Tiff | Format::Tiff8 => "tif",
            Format::WebP => "webp",
            Format::JpegXl => "jxl",
        }
    }

    /// Whether the sheet's Quality says anything of the file.
    pub fn has_quality(self) -> bool {
        matches!(self, Format::Jpeg | Format::JpegXl)
    }

    /// The format a path's extension asks for: a `.tif` is the 16-bit
    /// TIFF ([`Format::over_path`] keeps an 8-bit one asked for).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" => Some(Format::Jpeg),
            "png" => Some(Format::Png),
            "tif" | "tiff" => Some(Format::Tiff),
            "webp" => Some(Format::WebP),
            "jxl" => Some(Format::JpegXl),
            _ => None,
        }
    }

    /// The format to write `path` in when `self` was asked for: the one
    /// its extension names, but `self` where the two share an
    /// extension (an 8-bit TIFF to a `.tif`); `self` when it names none.
    pub fn over_path(self, path: &Path) -> Self {
        match Self::from_path(path) {
            Some(f) if f.extension() == self.extension() => self,
            Some(f) => f,
            None => self,
        }
    }

    /// The file chooser's filter for the format.
    #[cfg(any(test, feature = "testing"))]
    pub fn globs(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["*.jpg", "*.jpeg"],
            Format::Png => &["*.png"],
            Format::Tiff | Format::Tiff8 => &["*.tif", "*.tiff"],
            Format::WebP => &["*.webp"],
            Format::JpegXl => &["*.jxl"],
        }
    }
}
