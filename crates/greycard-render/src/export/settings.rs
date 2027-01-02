//! What an export is: the sheet's choices and what follows from them.

use greycard_core::develop::sharpen;
use greycard_core::exif::Rights;

use super::format::Format;
use super::output::Output;
use super::resize::fit_size;
use super::space::Space;
use crate::border::Border;
use crate::watermark::Mark;

/// Output sharpening: how much a resized export is sharpened after
/// its resize, which softens it. The capture sharpening's
/// deconvolution (§21) again, on the small picture, under a point
/// spread that is the resize's rather than the lens's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sharpen {
    Off,
    Low,
    #[default]
    Standard,
    High,
}

impl Sharpen {
    pub const ALL: [Sharpen; 4] = [Sharpen::Off, Sharpen::Low, Sharpen::Standard, Sharpen::High];

    pub fn name(self) -> &'static str {
        match self {
            Sharpen::Off => "Off",
            Sharpen::Low => "Low",
            Sharpen::Standard => "Standard",
            Sharpen::High => "High",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The deconvolution's options for the level, or none when off.
    /// A Lanczos downsize leaves a point spread of about half a pixel,
    /// so the radius sits near the narrowest the deconvolution
    /// assumes, and the levels differ mostly in how far it iterates;
    /// the contrast threshold is measured on the resized picture as the
    /// capture sharpening measures its own, so its flat parts keep
    /// their grain. An enlarging takes the same: at 1.25, 1.5, and 2
    /// times, the radius nearest to the picture from before it was made
    /// smaller by as much was 0.45 to 0.7.
    pub fn options(self) -> Option<sharpen::SharpenOptions> {
        let (radius, iterations) = match self {
            Sharpen::Off => return None,
            Sharpen::Low => (0.45, 20),
            Sharpen::Standard => (0.55, 20),
            Sharpen::High => (0.65, 20),
        };
        Some(sharpen::SharpenOptions {
            radius: sharpen::Radius::Fixed(radius),
            iterations,
            contrast: sharpen::Threshold::Auto,
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        })
    }
}

/// How much larger than the picture an export at its own size is made.
/// Fixed steps, by the same Lanczos as the downsize: it draws the
/// picture's pixels over more of them and adds no detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Enlarge {
    #[default]
    Off,
    X125,
    X150,
    X200,
}

impl Enlarge {
    pub const ALL: [Enlarge; 4] = [Enlarge::Off, Enlarge::X125, Enlarge::X150, Enlarge::X200];

    pub fn name(self) -> &'static str {
        match self {
            Enlarge::Off => "Off",
            Enlarge::X125 => "1.25x",
            Enlarge::X150 => "1.5x",
            Enlarge::X200 => "2x",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }

    /// Each side of the export over the picture's.
    pub fn factor(self) -> f64 {
        match self {
            Enlarge::Off => 1.0,
            Enlarge::X125 => 1.25,
            Enlarge::X150 => 1.5,
            Enlarge::X200 => 2.0,
        }
    }
}

/// What an export says about where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metadata {
    /// The camera's EXIF, and in the XMP the source's name, what the
    /// sheet asked for and the edit that made it.
    #[default]
    All,
    /// All of that but the edit: a picture to hand on without the
    /// recipe.
    NoEdit,
    /// Nothing but the profile: no EXIF, no XMP. The camera, the time,
    /// any location, and the user's own author and copyright
    /// ([`Settings::rights`]) stay behind.
    None,
}

impl Metadata {
    pub const ALL: [Metadata; 3] = [Metadata::All, Metadata::NoEdit, Metadata::None];

    pub fn name(self) -> &'static str {
        match self {
            Metadata::All => "All",
            Metadata::NoEdit => "No edit",
            Metadata::None => "None",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }
}

/// What an export is.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub format: Format,
    /// JPEG quality, 1 to 100.
    pub quality: u8,
    /// The long side in pixels; none is the picture's own size. Never
    /// enlarges: [`Settings::enlarge`] does.
    pub long_edge: Option<u32>,
    /// How much larger than its own size the picture is made; read only
    /// where `long_edge` asks for no size.
    pub enlarge: Enlarge,
    pub space: Output,
    /// Write the space's ICC profile into the file. Only an sRGB file
    /// may go without one: any other space writes it whatever this
    /// says ([`Settings::embeds_profile`]).
    pub embed_profile: bool,
    /// Sharpening after the resize; nothing without one.
    pub sharpen: Sharpen,
    /// What the file says about where it came from.
    pub metadata: Metadata,
    /// A band added round the picture after its resize and sharpening,
    /// before the mark; the long edge is the picture's, without it.
    pub border: Option<Border>,
    /// A mark laid over the picture after its resize, and over the
    /// border when there is one.
    pub watermark: Option<Mark>,
    /// The user's author and copyright, over the camera's; written
    /// under every `metadata` but [`Metadata::None`], which writes
    /// nothing. Not the sheet's: the settings' or the command line's,
    /// laid on by the caller.
    pub rights: Rights,
    /// Whether eight bits may be dithered ([`dithered`](super::dithered)) rather than
    /// rounded; a JPEG is only at [`DITHER_JPEG_QUALITY`](super::DITHER_JPEG_QUALITY) and above.
    /// On for a picture to look at. Off for one a model reads, where a
    /// region rendered alone must be the whole picture's pixels to the
    /// byte; for a picture whose file had 8 bits, whose values are on
    /// the grid already and never were smooth (§50: untouched, it
    /// comes out as it went in); and for a picture kept as a JPEG
    /// thumbnail under the threshold. Not the sheet's.
    pub dither: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Jpeg,
            quality: 92,
            long_edge: None,
            enlarge: Enlarge::Off,
            space: Space::Srgb.into(),
            embed_profile: true,
            sharpen: Sharpen::Standard,
            metadata: Metadata::All,
            border: None,
            watermark: None,
            rights: Rights::default(),
            dither: true,
        }
    }
}

/// The sheet's name for the picture's own size.
pub const FULL: &str = "Full";

/// The sizes the panel offers, by name; `CUSTOM` beside them takes
/// its pixels from a field.
pub const SIZES: [(&str, Option<u32>); 4] = [
    (FULL, None),
    ("4096", Some(4096)),
    ("2048", Some(2048)),
    ("1024", Some(1024)),
];

/// The sheet's name for a long edge typed in.
pub const CUSTOM: &str = "Custom";

/// The smallest long edge a typed number can ask for; under it the
/// number is a slip, not a picture.
pub const MIN_EDGE: u32 = 16;

/// The long edge the sheet's choice asks for: a size by name, the
/// typed pixels for `CUSTOM`, and the picture's own (none) for `Full`
/// or for text that is not a size.
pub fn long_edge(size: &str, custom: &str) -> Option<u32> {
    if size == CUSTOM {
        return parse_edge(custom);
    }
    SIZES
        .iter()
        .find(|(name, _)| *name == size)
        .and_then(|(_, edge)| *edge)
}

/// A typed long edge: whole pixels, `MIN_EDGE` or more, spaces
/// around it forgiven; anything else is no size at all.
pub fn parse_edge(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| *n >= MIN_EDGE)
}

impl Settings {
    /// The size a picture of `width` by `height` is resized to: down to
    /// the long edge asked for, or up by [`Settings::enlarge`] where
    /// none is; none when it keeps its own.
    pub fn resized(&self, width: usize, height: usize) -> Option<(u32, u32)> {
        if self.long_edge.is_some() {
            return fit_size(width, height, self.long_edge);
        }
        if self.enlarge == Enlarge::Off {
            return None;
        }
        let side = |n: usize| (n as f64 * self.enlarge.factor()).round() as u32;
        Some((side(width), side(height)))
    }

    /// Whether the export is made larger than the picture.
    pub fn enlarges(&self) -> bool {
        self.long_edge.is_none() && self.enlarge != Enlarge::Off
    }

    /// The sheet as a frame under `edit` is exported by it: with the
    /// sheet's Sharpen off where the edit's Output sharpen acts (the
    /// picture's on, or a mask adding to it), since that sharpen is in
    /// the pixels of the picture made and a second after the resize
    /// stacks on it. A mask's take alone does not act. Per frame, so a
    /// set mixes both.
    pub fn for_edit(&self, edit: &greycard_edit::Edit) -> std::borrow::Cow<'_, Settings> {
        if self.sharpen != Sharpen::Off && edit.output_sharpens() {
            std::borrow::Cow::Owned(Settings {
                sharpen: Sharpen::Off,
                ..self.clone()
            })
        } else {
            std::borrow::Cow::Borrowed(self)
        }
    }

    /// The space whose curve and profile the file's values take: the
    /// space asked for, but sRGB for a grey one in a WebP. A WebP's
    /// pixels are always color (its lossless form is ARGB, where a grey
    /// profile means nothing), so the grey picture goes in as three
    /// equal channels under sRGB's profile: the same light as the grey
    /// file's, and no color.
    pub fn file_space(&self) -> Output {
        if self.space.is_grey() && self.format == Format::WebP {
            Space::Srgb.into()
        } else {
            self.space.clone()
        }
    }

    /// Whether the file says its color: always but in sRGB, where the
    /// switch decides, and in a JPEG XL, whose header names a space
    /// whatever is asked. A file in any other space without its
    /// profile is read as sRGB by every viewer, flat and washed out,
    /// so the switch's off is taken only where nothing is lost. The
    /// space is the file's ([`Settings::file_space`]): a grey WebP is
    /// sRGB's.
    pub fn embeds_profile(&self) -> bool {
        self.embed_profile || self.forces_profile()
    }

    /// Whether the file says its color whatever the switch says.
    pub fn forces_profile(&self) -> bool {
        self.format == Format::JpegXl || self.file_space() != Space::Srgb
    }

    /// What the sheet asked for, in words, for the export's XMP.
    pub fn describe(&self) -> String {
        let mut s = self.format.name().to_string();
        if self.format.has_quality() {
            s.push_str(&format!(" quality {}", self.quality));
        }
        match self.long_edge {
            Some(edge) => s.push_str(&format!(", long edge {edge}")),
            None if self.enlarges() => {
                s.push_str(&format!(", enlarged {}", self.enlarge.name()));
            }
            None => s.push_str(", full size"),
        }
        s.push_str(&format!(", {}", self.space.name()));
        if !self.embeds_profile() {
            s.push_str(" without its profile");
        }
        if self.sharpen != Sharpen::Off && (self.long_edge.is_some() || self.enlarges()) {
            s.push_str(&format!(", output sharpening {}", self.sharpen.name()));
        }
        if let Some(b) = &self.border {
            let percent = (b.width * 1000.0).round() / 10.0;
            s.push_str(&match b.color {
                crate::border::Color::Match => {
                    format!(", a border {percent} % in the picture's mean color")
                }
                c => format!(", a {} border {percent} %", c.name().to_lowercase()),
            });
        }
        match self.watermark.as_ref().map(|m| &m.kind) {
            Some(crate::watermark::Kind::Text { .. }) => s.push_str(", a text watermark"),
            Some(crate::watermark::Kind::Image { .. }) => s.push_str(", an image watermark"),
            None => {}
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_sheets_size_names_a_long_edge() {
        assert_eq!(long_edge("Full", "1600"), None);
        assert_eq!(long_edge("2048", "1600"), Some(2048));
        assert_eq!(long_edge(CUSTOM, "1600"), Some(1600));
        assert_eq!(long_edge(CUSTOM, " 3000 "), Some(3000));
        // Not a size: the picture's own, as Full.
        assert_eq!(long_edge(CUSTOM, ""), None);
        assert_eq!(long_edge(CUSTOM, "big"), None);
        assert_eq!(long_edge(CUSTOM, "-5"), None);
        assert_eq!(long_edge(CUSTOM, "1.5e3"), None);
        assert_eq!(long_edge(CUSTOM, "8"), None);
        assert_eq!(long_edge(CUSTOM, "16"), Some(16));
        // A name from another version is the picture's own too.
        assert_eq!(long_edge("Huge", "1600"), None);
    }

    /// Enlarge acts at the picture's own size alone, and the export's
    /// account of itself says it.
    #[test]
    fn an_enlarging_is_of_the_full_size() {
        for e in Enlarge::ALL {
            assert_eq!(Enlarge::from_name(e.name()), Some(e));
        }
        let of = |long_edge, enlarge| Settings {
            long_edge,
            enlarge,
            ..Settings::default()
        };
        assert_eq!(of(None, Enlarge::Off).resized(6000, 4000), None);
        assert_eq!(
            of(None, Enlarge::X125).resized(6001, 4001),
            Some((7501, 5001))
        );
        assert_eq!(
            of(None, Enlarge::X150).resized(6000, 4000),
            Some((9000, 6000))
        );
        assert_eq!(
            of(None, Enlarge::X200).resized(6000, 4000),
            Some((12000, 8000))
        );
        // A long edge asked for is what the export is made at, and one
        // over the picture's leaves it as it is.
        let small = of(Some(3000), Enlarge::X200);
        assert_eq!(small.resized(6000, 4000), Some((3000, 2000)));
        assert!(!small.enlarges());
        assert_eq!(of(Some(9000), Enlarge::X200).resized(6000, 4000), None);

        let said = of(None, Enlarge::X150).describe();
        assert!(
            said.contains(", enlarged 1.5x,") && said.contains("output sharpening Standard"),
            "{said}"
        );
        assert!(!small.describe().contains("enlarged"));
    }

    #[test]
    fn names_and_extensions_round_trip() {
        for f in Format::ALL {
            assert_eq!(Format::from_name(f.name()), Some(f));
            // A `.tif` is the 16-bit TIFF unless the 8-bit one is asked for.
            assert_eq!(
                Format::from_path(Path::new(&format!("a.{}", f.extension()))),
                Some(if f == Format::Tiff8 { Format::Tiff } else { f })
            );
            assert_eq!(f.over_path(Path::new(&format!("a.{}", f.extension()))), f);
        }
        assert_eq!(Format::from_path(Path::new("a.JPEG")), Some(Format::Jpeg));
        assert_eq!(Format::from_path(Path::new("a.cr3")), None);
        for s in Space::ALL {
            assert_eq!(Space::from_name(s.name()), Some(s));
        }
        for s in Sharpen::ALL {
            assert_eq!(Sharpen::from_name(s.name()), Some(s));
        }
        assert!(Sharpen::Off.options().is_none());
    }
}
