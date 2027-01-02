//! What an export's values are in: one of our spaces or a loaded
//! profile, and the key a sheet keeps it under.

use std::path::Path;

use anyhow::{Result, bail};
use greycard_core::RgbSpace;
use greycard_core::color::{CAT, WORKING_SPACE};

use super::space::Space;
use crate::export::file_profile::{FileProfile, Refused};

/// What an export's values are in: one of our spaces, or an RGB matrix
/// profile loaded from a file ([`FileProfile`]), whose own bytes the
/// file embeds. The finish takes either to its linear RGB by a matrix
/// from the working space and brings it into that cube by the gamut
/// op, as for any space; only the curve after it and the profile
/// differ.
///
/// A sheet naming a file that does not serve (gone, changed into one
/// we refuse) is [`Output::Unusable`]: kept with its reason so the
/// export refuses it ([`Output::check`]) rather than write the picture
/// in another space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Space(Space),
    File(std::sync::Arc<FileProfile>),
    Unusable {
        path: std::path::PathBuf,
        why: Refused,
    },
}

impl From<Space> for Output {
    fn from(space: Space) -> Self {
        Output::Space(space)
    }
}

impl PartialEq<Space> for Output {
    fn eq(&self, other: &Space) -> bool {
        matches!(self, Output::Space(s) if s == other)
    }
}

impl Output {
    /// The output a sheet names by `key`: a space's name, else a
    /// profile file by its whole path ([`file_key`]), loaded, whatever
    /// its name ends in; none for any other name, as a space from
    /// another version is.
    pub fn from_key(key: &str) -> Option<Output> {
        if let Some(space) = Space::from_name(key) {
            return Some(Output::Space(space));
        }
        let path = file_key(key)?;
        Some(match FileProfile::load(path) {
            Ok(p) => Output::File(p),
            Err(why) => {
                tracing::debug!("the export profile {}: {why}", path.display());
                Output::Unusable {
                    path: path.to_path_buf(),
                    why,
                }
            }
        })
    }

    /// As a sheet keeps it: the space's name, or the file's path.
    pub fn key(&self) -> String {
        match self {
            Output::Space(s) => s.name().to_string(),
            Output::File(p) => p.path().to_string_lossy().into_owned(),
            Output::Unusable { path, .. } => path.to_string_lossy().into_owned(),
        }
    }

    /// The name it goes by: a space's, or a profile's description.
    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Output::Space(s) => s.name().into(),
            Output::File(p) => p.description().into(),
            Output::Unusable { path, .. } => path.to_string_lossy(),
        }
    }

    /// The space, when it is one of ours.
    pub fn space(&self) -> Option<Space> {
        match self {
            Output::Space(s) => Some(*s),
            _ => None,
        }
    }

    /// Whether the export may be written in it, and why not.
    pub fn check(&self) -> Result<()> {
        match self {
            Output::Unusable { path, why } => {
                bail!(
                    "the profile {} cannot be exported to: {why}",
                    path.display()
                )
            }
            _ => Ok(()),
        }
    }

    pub fn is_grey(&self) -> bool {
        self.space().is_some_and(Space::is_grey)
    }

    /// As [`Space::in_color`]: a profile's own.
    pub fn in_color(&self) -> Output {
        match self {
            Output::Space(s) => Output::Space(s.in_color()),
            other => other.clone(),
        }
    }

    /// The working space to this one, linear, rows. An unusable file's
    /// is sRGB's, never written ([`Output::check`]).
    pub fn matrix(&self) -> [[f32; 3]; 3] {
        match self {
            Output::Space(s) => s.matrix(),
            Output::File(p) => p.matrix(),
            Output::Unusable { .. } => Space::Srgb.matrix(),
        }
    }

    /// Channel `channel`'s value the finish encoded with the sRGB
    /// curve, recoded with this output's curve for it
    /// ([`Space::recode`], [`FileProfile::recode`]).
    pub fn recode(&self, channel: usize, v: f32) -> f32 {
        match self {
            Output::Space(s) => s.recode(v),
            Output::File(p) => p.recode(channel, v),
            Output::Unusable { .. } => v,
        }
    }

    /// The profile a file in it embeds: a space's, built, or the
    /// loaded file's bytes as they are.
    pub fn icc(&self) -> Result<Vec<u8>> {
        self.check()?;
        match self {
            Output::Space(s) => s.icc(),
            Output::File(p) => Ok(p.bytes().to_vec()),
            Output::Unusable { .. } => unreachable!("checked"),
        }
    }

    /// The profile of the encoding the finish hands the viewport's
    /// display table ([`Space::finish_icc`]); an unusable file's is
    /// sRGB's, as its matrix is.
    pub fn finish_icc(&self) -> Result<Vec<u8>> {
        match self {
            Output::Space(s) => s.finish_icc(),
            Output::File(p) => p.finish_icc(),
            Output::Unusable { .. } => Space::Srgb.finish_icc(),
        }
    }

    /// Linear sRGB to this output's linear RGB, rows; none for sRGB.
    pub(crate) fn srgb_to_this(&self) -> Option<[[f32; 3]; 3]> {
        if *self == Space::Srgb {
            return None;
        }
        if let Output::Space(s) = self {
            return Some(
                RgbSpace::SRGB
                    .to_space_matrix(&s.rgb(), CAT)
                    .expect("sRGB reaches every output space")
                    .rows
                    .map(|row| row.map(|v| v as f32)),
            );
        }
        let to_working = RgbSpace::SRGB
            .to_space_matrix(&WORKING_SPACE, CAT)
            .expect("sRGB reaches the working space")
            .rows
            .map(|row| row.map(|v| v as f32));
        Some(greycard_core::color::mul3(self.matrix(), to_working))
    }
}

/// The profile file a sheet's color space names, when it names one:
/// a whole path that is no space's name. A relative one names none,
/// as it would be read against wherever the program was started.
pub fn file_key(key: &str) -> Option<&Path> {
    let path = Path::new(key);
    (Space::from_name(key).is_none() && path.is_absolute()).then_some(path)
}

/// The key a sheet keeps a profile file under: its path, when the path
/// is whole and its text reads back as the same path ([`file_key`]);
/// none for one that would not, which a chooser can answer with (a
/// name that is not UTF-8, a relative path).
pub fn key_of_file(path: &Path) -> Option<String> {
    let key = path.to_str()?;
    (file_key(key) == Some(path)).then(|| key.to_string())
}
