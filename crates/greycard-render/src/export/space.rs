//! The output spaces: their primaries, curves, and profiles.

use anyhow::{Context, Result};
use greycard_core::RgbSpace;
use greycard_core::color::{CAT, WORKING_SPACE};

/// Adobe RGB (1998)'s transfer function: a pure power, 563/256. The
/// monitor profile of the same name reads this too.
pub const ADOBE_RGB_GAMMA: f64 = 563.0 / 256.0;

/// ProPhoto RGB's transfer function as its common profile (the one
/// Photoshop and Lightroom embed) has it: a pure power, 1.8 as a
/// profile's single gamma entry holds it, 461/256. ROMM RGB's own
/// encoding (ISO 22028-2) is linear, by 16, under 1/512 and the same
/// power over it; the two meet at 1/512 and part only in the deepest
/// shadow, under an encoded 1/32. A file is read through its profile,
/// so we encode the curve the profile everyone embeds says.
pub const PROPHOTO_GAMMA: f64 = 461.0 / 256.0;

/// The output's primaries and transfer function. sRGB, Display P3 and
/// Rec.2020 take the sRGB curve; Adobe RGB and ProPhoto RGB take their
/// own gammas. The embedded profile says which.
///
/// ProPhoto's white is D50 and the working space's D65: its matrix
/// adapts by Bradford ([`CAT`]), as every profile's colorants do on
/// their way to the connection space, so a color is the same light
/// in each.
///
/// A grey space ([`Space::GREY`]) is one channel under a curve of its
/// own: the picture is finished as for sRGB and taken to its [`luma`](super::luma)
/// at the end, so color anywhere in it, toning and grain's dyes among
/// it, is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Srgb,
    DisplayP3,
    Rec2020,
    AdobeRgb,
    ProPhotoRgb,
    GreyGamma22,
}

impl Space {
    /// The color spaces.
    pub const ALL: [Space; 5] = [
        Space::Srgb,
        Space::DisplayP3,
        Space::Rec2020,
        Space::AdobeRgb,
        Space::ProPhotoRgb,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Space::Srgb => "sRGB",
            Space::DisplayP3 => "Display P3",
            Space::Rec2020 => "Rec.2020",
            Space::AdobeRgb => "Adobe RGB",
            Space::ProPhotoRgb => "ProPhoto RGB",
            Space::GreyGamma22 => "Gray Gamma 2.2",
        }
    }

    /// The name its profile gives itself. Adobe's names are its marks,
    /// and ProPhoto is Kodak's: the profile says "compatible", as
    /// darktable's and RawTherapee's do.
    fn description(self) -> &'static str {
        match self {
            Space::AdobeRgb => "Adobe RGB (compatible)",
            Space::ProPhotoRgb => "ProPhoto RGB (compatible)",
            Space::GreyGamma22 => "Gray Gamma 2.2 (compatible)",
            _ => self.name(),
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain(Self::GREY)
            .find(|s| s.name() == name)
    }

    /// The grey spaces.
    pub const GREY: [Space; 1] = [Space::GreyGamma22];

    pub fn is_grey(self) -> bool {
        Self::GREY.contains(&self)
    }

    /// The color space a grey one's picture is finished in, sRGB, for
    /// what shows or hands over the picture in color; a color space is
    /// its own.
    pub fn in_color(self) -> Space {
        if self.is_grey() { Space::Srgb } else { self }
    }

    /// The primaries; sRGB's for a grey space, whose picture is finished
    /// as sRGB's is.
    pub(crate) fn rgb(self) -> RgbSpace {
        match self {
            Space::Srgb => RgbSpace::SRGB,
            Space::DisplayP3 => RgbSpace::DISPLAY_P3,
            Space::Rec2020 => RgbSpace::REC2020,
            Space::AdobeRgb => RgbSpace::ADOBE_RGB,
            Space::ProPhotoRgb => RgbSpace::PROPHOTO,
            Space::GreyGamma22 => RgbSpace::SRGB,
        }
    }

    /// The gamma of a space whose transfer function is a pure power;
    /// `None` for the spaces under the sRGB curve.
    pub(super) fn gamma(self) -> Option<f64> {
        match self {
            // 2.2 as a profile's single gamma entry holds it, in 256ths.
            Space::AdobeRgb | Space::GreyGamma22 => Some(ADOBE_RGB_GAMMA),
            Space::ProPhotoRgb => Some(PROPHOTO_GAMMA),
            Space::Srgb | Space::DisplayP3 | Space::Rec2020 => None,
        }
    }

    /// A value the finish encoded with the sRGB curve, recoded with
    /// this space's own. The finish encodes every picture with the
    /// sRGB curve (its curves and look tables work on that encoding);
    /// the spaces under it keep the value as it is, so their files are
    /// what they were.
    pub fn recode(self, v: f32) -> f32 {
        match self.gamma() {
            None => v,
            Some(g) => crate::finish::decode(v).max(0.0).powf((1.0 / g) as f32),
        }
    }

    /// The working space to this one, linear, rows.
    pub fn matrix(self) -> [[f32; 3]; 3] {
        WORKING_SPACE
            .to_space_matrix(&self.rgb(), CAT)
            .expect("the working space reaches every output space")
            .rows
            .map(|row| row.map(|v| v as f32))
    }

    /// An ICC profile for the space: its primaries and white, its
    /// transfer curve, and its name. Built once a process: lcms stamps the
    /// header with the second the profile was made, so two builds
    /// straddling a tick differ in four bytes, and an export's profile
    /// and a check of it a moment later must be the same bytes.
    ///
    /// A version 2 profile, built as Lightroom's and the common sRGB
    /// and Adobe RGB profiles are: Windows' photo viewer ignores a
    /// version 4 one and shows the file unmanaged.
    pub fn icc(self) -> Result<Vec<u8>> {
        self.cached_icc(false)
    }

    /// The profile of the encoding the finish hands the display table:
    /// the space's primaries under the sRGB curve, the same colors as
    /// `icc()` for the spaces that take it, in lcms's own version 4
    /// bytes since only lcms reads it. For Adobe RGB and ProPhoto RGB
    /// it differs in the curve too, and the table reading the finish's
    /// values through it shows the colors the file's own values
    /// (`recode`) hold.
    pub fn finish_icc(self) -> Result<Vec<u8>> {
        self.in_color().cached_icc(true)
    }

    fn cached_icc(self, finish: bool) -> Result<Vec<u8>> {
        static BUILT: [std::sync::OnceLock<Vec<u8>>; 12] =
            [const { std::sync::OnceLock::new() }; 12];
        let slot = &BUILT[self as usize * 2 + usize::from(finish)];
        if let Some(bytes) = slot.get() {
            return Ok(bytes.clone());
        }
        let bytes = if finish {
            self.build_finish_icc()?
        } else if self.is_grey() {
            self.build_grey_icc()?
        } else {
            self.build_icc()?
        };
        Ok(slot.get_or_init(|| bytes).clone())
    }

    /// The version 4 profile lcms builds from the primaries, with
    /// parametric curves: the finish's view, which only lcms reads,
    /// and the colorants the exported profile copies.
    fn v4_profile(self, finish: bool) -> Result<lcms2::Profile> {
        use lcms2::{CIExyY, CIExyYTRIPLE, Locale, MLU, Profile, Tag, TagSignature, ToneCurve};
        let s = self.rgb();
        let point = |x: f64, y: f64| CIExyY { x, y, Y: 1.0 };
        let white = point(s.white.x, s.white.y);
        let primaries = CIExyYTRIPLE {
            Red: point(s.red.x, s.red.y),
            Green: point(s.green.x, s.green.y),
            Blue: point(s.blue.x, s.blue.y),
        };
        // The sRGB transfer function, lcms's parametric type 4; or a
        // gamma, type 1.
        let curve = match self.gamma().filter(|_| !finish) {
            Some(g) => ToneCurve::new_parametric(1, &[g])
                .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?,
            None => ToneCurve::new_parametric(
                4,
                &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045],
            )
            .map_err(|e| anyhow::anyhow!("the sRGB curve: {e}"))?,
        };
        let mut profile = Profile::new_rgb(&white, &primaries, &[&curve, &curve, &curve])
            .map_err(|e| anyhow::anyhow!("building the {} profile: {e}", self.name()))?;
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description));
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright));
        Ok(profile)
    }

    fn build_finish_icc(self) -> Result<Vec<u8>> {
        self.v4_profile(true)?
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }

    fn build_icc(self) -> Result<Vec<u8>> {
        use lcms2::{
            CIEXYZ, ColorSpaceSignature, Locale, MLU, Profile, ProfileClassSignature, Tag,
            TagSignature, ToneCurve,
        };
        let colorants = self.v4_profile(false)?;
        let colorant = |sig: TagSignature| -> Result<CIEXYZ> {
            match colorants.read_tag(sig) {
                Tag::CIEXYZ(xyz) => Ok(*xyz),
                _ => anyhow::bail!("the {} profile has no {sig:?}", self.name()),
            }
        };
        let s = self.rgb();
        // Version 2's white point is the space's own white, the
        // colorants staying D50 adapted; lcms reads a version 2
        // display profile's white as D50 whatever it says. A D50
        // space's is the connection space's to the digit, which the
        // colorants lcms adapted to it sum to.
        let d50 = greycard_core::illuminant::D50;
        let white = if (s.white.x - d50.x).abs() < 1e-4 && (s.white.y - d50.y).abs() < 1e-4 {
            PCS_D50
        } else {
            CIEXYZ {
                X: s.white.x / s.white.y,
                Y: 1.0,
                Z: (1.0 - s.white.x - s.white.y) / s.white.y,
            }
        };
        // Version 2 has no parametric curves: a single gamma entry is
        // its pure power, and the sRGB curve a table.
        let curve = match self.gamma() {
            Some(g) => ToneCurve::new_parametric(1, &[g])
                .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?,
            None => {
                let table: Vec<u16> = (0..1024)
                    .map(|i| {
                        let v = i as f64 / 1023.0;
                        let lin = if v <= 0.04045 {
                            v / 12.92
                        } else {
                            ((v + 0.055) / 1.055).powf(2.4)
                        };
                        (lin * 65535.0).round() as u16
                    })
                    .collect();
                ToneCurve::new_tabulated(&table)
            }
        };
        let mut profile = Profile::new_placeholder();
        // The version first: lcms picks each tag's type by the version
        // when the tag is written.
        profile.set_version(2.1);
        profile.set_device_class(ProfileClassSignature::DisplayClass);
        profile.set_color_space(ColorSpaceSignature::RgbData);
        profile.set_pcs(ColorSpaceSignature::XYZData);
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        let written = [
            profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description)),
            profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright)),
            profile.write_tag(TagSignature::MediaWhitePointTag, Tag::CIEXYZ(&white)),
            profile.write_tag(
                TagSignature::RedColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::RedColorantTag)?),
            ),
            profile.write_tag(
                TagSignature::GreenColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::GreenColorantTag)?),
            ),
            profile.write_tag(
                TagSignature::BlueColorantTag,
                Tag::CIEXYZ(&colorant(TagSignature::BlueColorantTag)?),
            ),
            profile.write_tag(TagSignature::RedTRCTag, Tag::ToneCurve(&curve)),
            // One curve the three channels share, as Lightroom's do.
            profile.link_tag(TagSignature::GreenTRCTag, TagSignature::RedTRCTag),
            profile.link_tag(TagSignature::BlueTRCTag, TagSignature::RedTRCTag),
        ];
        anyhow::ensure!(
            written.iter().all(|w| *w),
            "writing the {} profile's tags",
            self.name()
        );
        profile
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }

    /// A grey space's profile: version 2, as [`Space::build_icc`]'s is,
    /// one curve, its gamma, and no colorants.
    fn build_grey_icc(self) -> Result<Vec<u8>> {
        use lcms2::{
            ColorSpaceSignature, Locale, MLU, Profile, ProfileClassSignature, Tag, TagSignature,
            ToneCurve,
        };
        let gamma = self
            .gamma()
            .with_context(|| format!("the {} curve", self.name()))?;
        let curve = ToneCurve::new_parametric(1, &[gamma])
            .map_err(|e| anyhow::anyhow!("the {} curve: {e}", self.name()))?;
        let mut profile = Profile::new_placeholder();
        profile.set_version(2.1);
        profile.set_device_class(ProfileClassSignature::DisplayClass);
        profile.set_color_space(ColorSpaceSignature::GrayData);
        profile.set_pcs(ColorSpaceSignature::XYZData);
        let mut description = MLU::new(1);
        description.set_text_ascii(self.description(), Locale::none());
        let mut copyright = MLU::new(1);
        copyright.set_text_ascii("No copyright, use freely", Locale::none());
        // No primaries to have a white: the connection space's.
        let written = [
            profile.write_tag(TagSignature::ProfileDescriptionTag, Tag::MLU(&description)),
            profile.write_tag(TagSignature::CopyrightTag, Tag::MLU(&copyright)),
            profile.write_tag(TagSignature::MediaWhitePointTag, Tag::CIEXYZ(&PCS_D50)),
            profile.write_tag(TagSignature::GrayTRCTag, Tag::ToneCurve(&curve)),
        ];
        anyhow::ensure!(
            written.iter().all(|w| *w),
            "writing the {} profile's tags",
            self.name()
        );
        profile
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the {} profile: {e}", self.name()))
    }
}

/// The profile connection space's white, D50, as ICC gives it.
pub(super) const PCS_D50: lcms2::CIEXYZ = lcms2::CIEXYZ {
    X: 0.9642,
    Y: 1.0,
    Z: 0.8249,
};

#[cfg(test)]
mod tests;
