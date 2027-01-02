//! What the reader answers: the maker, the style, and the settings
//! that adapt to the scene ([`CameraStyle`]), and the read that sends
//! a file to its maker's reader.

use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use super::canon::canon_cr3;
use super::fujifilm::fujifilm_raf;
use super::hasselblad::hasselblad;
use super::leica::leica;
use super::nikon::nikon_from_note;
use super::olympus::olympus_from_note;
use super::panasonic::{panasonic_from_jpeg, panasonic_from_note};
use super::ricoh::ricoh;
use super::sony::sony_from_note;
use super::tiff::{TAG_DNG_VERSION, TAG_MAKE, Tiff, find, maker_note, read_up_to, tiff_ifd0};
use crate::decode::rawler_backend::{RAF_MAGIC, guarded, half_copy_at};
use crate::error::Result;

/// Who made the camera, as far as the reader tells makers apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Maker {
    Canon,
    Fujifilm,
    Nikon,
    Sony,
    Panasonic,
    /// Olympus, whose Make is "OLYMPUS IMAGING CORP.", "OLYMPUS
    /// CORPORATION" or "OLYMPUS OPTICAL CO.,LTD".
    Olympus,
    /// OM Digital Solutions, Olympus's camera business since 2021 and
    /// the OM System bodies' Make. The same maker note as Olympus's.
    OmDigital,
    /// Hasselblad, whose bodies render their JPEG one way
    /// ([`hasselblad`]).
    Hasselblad,
    /// Leica, whose Make is "Leica Camera AG" ([`leica`]).
    Leica,
    /// Ricoh, whose Make is "RICOH IMAGING COMPANY, LTD." ([`ricoh`]).
    /// The Pentax bodies Ricoh made carry the same Make; only a GR is
    /// read, and [`CameraStyle::read`] returns `None` for the others,
    /// as for a maker not read.
    Ricoh,
    /// Any other maker. [`CameraStyle::read`] returns `None` for one.
    Other,
}

impl Maker {
    /// The maker named by an EXIF `Make` string.
    pub fn from_make(make: &str) -> Maker {
        let make = make.trim().to_ascii_lowercase();
        if make.starts_with("canon") {
            Maker::Canon
        } else if make.starts_with("fujifilm") {
            Maker::Fujifilm
        } else if make.starts_with("nikon") {
            Maker::Nikon
        } else if make.starts_with("sony") {
            Maker::Sony
        } else if make.starts_with("panasonic") {
            Maker::Panasonic
        } else if make.starts_with("olympus") {
            Maker::Olympus
        } else if make.starts_with("om digital") {
            Maker::OmDigital
        } else if make.starts_with("hasselblad") {
            Maker::Hasselblad
        } else if make.starts_with("leica") {
            Maker::Leica
        } else if make.starts_with("ricoh") {
            Maker::Ricoh
        } else {
            Maker::Other
        }
    }

    /// The maker's name as a group key begins with it: the start of
    /// the Make the camera writes, as a look's name strips it after the
    /// body's.
    pub fn name(self) -> &'static str {
        match self {
            Maker::Canon => "Canon",
            Maker::Fujifilm => "Fujifilm",
            Maker::Nikon => "Nikon",
            Maker::Sony => "Sony",
            Maker::Panasonic => "Panasonic",
            Maker::Olympus => "Olympus",
            Maker::OmDigital => "OM Digital Solutions",
            Maker::Hasselblad => "Hasselblad",
            Maker::Leica => "Leica",
            Maker::Ricoh => "Ricoh",
            Maker::Other => "Other",
        }
    }
}

/// What an adaptive setting does to the camera's rendering when it is
/// on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptiveKind {
    /// Bends the style's tone per scene and leaves the style in charge:
    /// Canon's Auto Lighting Optimizer and Highlight Tone Priority,
    /// Fujifilm's Dynamic Range, Nikon's Active D-Lighting, Sony's DRO,
    /// Panasonic's Intelligent D-Range, Olympus's Gradation. A frame
    /// with one on is still of its style's group, and fills a group
    /// short of fixed frames.
    Tone,
    /// Renders in place of the style, or draws over it: a scene or
    /// intelligent auto mode, a picture effect or filter, an in-camera
    /// HDR. A frame with one on is of no group.
    Replaces,
}

/// How far, or to what, a setting that is on was set, where the
/// reader says: what `greycard info` prints after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdaptiveValue {
    /// A step off the style's default: Contrast +4.
    Step(i32),
    /// A named level: Auto, Low.
    Level(&'static str),
}

impl std::fmt::Display for AdaptiveValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdaptiveValue::Step(v) => write!(f, "{v:+}"),
            AdaptiveValue::Level(l) => f.write_str(l),
        }
    }
}

/// One of the maker's scene-adaptive settings and whether it was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adaptive {
    pub name: &'static str,
    pub on: bool,
    /// False when the file did not carry the setting or carried a value
    /// the reader cannot name; `on` is then true, and the frame is of
    /// no group.
    pub known: bool,
    pub kind: AdaptiveKind,
    /// What it was set to, where the reader says; `None` for most.
    pub value: Option<AdaptiveValue>,
}

impl Adaptive {
    pub(in crate::decode) fn known(name: &'static str, on: bool) -> Adaptive {
        Adaptive {
            name,
            on,
            known: true,
            kind: AdaptiveKind::Tone,
            value: None,
        }
    }

    pub(in crate::decode) fn unknown(name: &'static str) -> Adaptive {
        Adaptive {
            name,
            on: true,
            known: false,
            kind: AdaptiveKind::Tone,
            value: None,
        }
    }

    /// A tone setting on at `value`.
    pub(in crate::decode) fn set(name: &'static str, value: AdaptiveValue) -> Adaptive {
        Adaptive {
            value: Some(value),
            ..Adaptive::known(name, true)
        }
    }

    /// The same setting, one that replaces the style.
    pub(in crate::decode) fn replacing(self) -> Adaptive {
        Adaptive {
            kind: AdaptiveKind::Replaces,
            ..self
        }
    }

    /// Whether this setting takes the frame out of its style's group:
    /// one that replaces the style and is on, or one not known.
    fn ungroups(&self) -> bool {
        !self.known || (self.on && self.kind == AdaptiveKind::Replaces)
    }
}

/// The rendering settings a raw carries for its camera JPEG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraStyle {
    pub maker: Maker,
    /// The picture style or film simulation as the maker names it:
    /// "Faithful", "Standard", "Auto", "Reala Ace", "Provia". A code
    /// the reader has no name for is `Unknown (code)`. `None` when the
    /// file does not say or the maker's tags are not read.
    pub style: Option<String>,
    /// Whether [`CameraStyle::style`] renders every frame the same
    /// way: false for a style that adapts to the scene itself (Canon's
    /// Auto, or a user style built on it) and for one the reader cannot
    /// name. True with no style for a maker whose bodies render one way
    /// and name it no style: Hasselblad.
    pub style_fixed: bool,
    /// The preset a user-defined style was built on, where the maker
    /// says: Canon's User Def. 1 to 3.
    pub base: Option<String>,
    /// Each scene-adaptive setting the maker has and whether it was on,
    /// in the maker's order. One the file leaves out or gives a value
    /// the reader cannot name is listed on and not known. Fujifilm's
    /// highlight and shadow tone, and Olympus's highlight, shadow and
    /// midtone, are listed only when they were moved off zero.
    pub adaptive: Vec<Adaptive>,
    /// The camera's own vignetting correction, where the file says.
    pub peripheral_correction: Option<bool>,
    /// Deterministic non-neutral settings on top of a fixed style at
    /// DR100, DR200, or DR400 (Manual or DR Auto): Fujifilm's Color,
    /// Color Chrome Effect, Color Chrome FX Blue, Highlight Tone,
    /// Shadow Tone, and look-side white balance shift, formatted in
    /// canonical order for naming a recipe group. `None` for neutral
    /// frames, Wide modes, D-Range Priority, unknown tag values, and
    /// other makers.
    pub recipe: Option<String>,
    /// What was set on top of the style, in words to show: "DR400,
    /// Color +2, Highlight -1, WB R+2 B-5". Unlike
    /// [`CameraStyle::recipe`], which names a group to fit, it is there
    /// at any dynamic range, says the white balance shift and the grain
    /// too, and leaves out a value not known. `None` with everything
    /// neutral, and for makers other than Fujifilm.
    pub settings: Option<String>,
}

impl CameraStyle {
    pub(in crate::decode) fn bare(maker: Maker) -> CameraStyle {
        CameraStyle {
            maker,
            style: None,
            style_fixed: false,
            base: None,
            adaptive: Vec::new(),
            peripheral_correction: None,
            recipe: None,
            settings: None,
        }
    }

    /// The rendering settings of the raw at `path`. `None` for a TIFF
    /// raw whose maker is not one of [`Maker`]'s named ones or is a Ricoh
    /// that is not a GR, and for a file that is neither a CR3, a RAF nor
    /// TIFF-based (a Canon CRW among them). An error is a
    /// file that could not be read, a CR3, RAF, NEF, ARW, RW2, ORF, M11
    /// DNG, or Ricoh GR DNG whose boxes or maker note are damaged, or a
    /// file that
    /// begins like a TIFF (`II`/`MM`) and is not a valid one.
    pub fn read(path: &Path) -> Result<Option<CameraStyle>> {
        guarded(
            || half_copy_at(path),
            || read_stream(BufReader::new(File::open(path)?)),
        )
    }

    /// A fixed style with every adaptive setting off: frames with this
    /// can be fitted.
    pub fn is_fixed(&self) -> bool {
        self.group_key().is_some() && self.adaptive.iter().all(|a| !a.on)
    }

    /// One line of what was read, as `greycard info` prints it: the
    /// group and "(fixed)" for a frame the match fits on; else the
    /// maker and style, "not fixed" (of its group) or "no group", and
    /// why: each setting on, with its value where the reader has one,
    /// and each not read. The camera's vignetting correction follows
    /// where the file says.
    pub fn summary(&self) -> String {
        let head = match (&self.style, self.style_fixed) {
            (Some(style), _) => format!("{} {style}", self.maker.name()),
            (None, true) => self.maker.name().to_string(),
            (None, false) => format!("{}, no style", self.maker.name()),
        };
        let mut out = if self.is_fixed() {
            format!("{head} (fixed)")
        } else {
            let mut why = Vec::new();
            if self.style.is_some() && !self.style_fixed {
                why.push("style not fixed".to_string());
            }
            for a in self.adaptive.iter().filter(|a| a.on) {
                why.push(match (a.known, a.value) {
                    (false, _) => format!("{} not read", a.name),
                    (true, Some(v)) => format!("{} {v}", a.name),
                    (true, None) => a.name.to_string(),
                });
            }
            let verdict = match self.group_key() {
                Some(_) => "not fixed",
                None => "no group",
            };
            match why.is_empty() {
                true if self.style.is_none() && !self.style_fixed => head,
                true => format!("{head}, {verdict}"),
                false => format!("{head}, {verdict}: {}", why.join(", ")),
            }
        };
        if let Some(on) = self.peripheral_correction {
            let on = if on { "on" } else { "off" };
            out.push_str(&format!("; peripheral correction {on}"));
        }
        out
    }

    /// The name frames are grouped under for a fit, the maker and the
    /// style: "Canon Faithful", "Fujifilm Reala Ace"; the maker alone,
    /// "Hasselblad", for one rendering that names no style. `None` when
    /// there is no style and the rendering is not fixed, when the style
    /// is itself adaptive, when a setting
    /// that replaces the style is on ([`AdaptiveKind::Replaces`]), and
    /// when a setting is not known: such a frame was not rendered by
    /// its style, or may not have been, and is never sampled for the
    /// style's fit. A tone setting on leaves the key: the frame is of
    /// the group, not fixed, and fills a group short of fixed frames.
    /// The key does not name the body; a caller fitting per body adds
    /// the model.
    pub fn group_key(&self) -> Option<String> {
        if self.adaptive.iter().any(Adaptive::ungroups) {
            return None;
        }
        match &self.style {
            _ if !self.style_fixed => None,
            Some(style) => Some(format!("{} {style}", self.maker.name())),
            None => Some(self.maker.name().to_string()),
        }
    }
}

/// [`CameraStyle::read`] on any seekable source, unguarded.
pub(crate) fn read_stream(mut file: impl Read + Seek) -> Result<Option<CameraStyle>> {
    let mut head = [0u8; 16];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    file.seek(SeekFrom::Start(0))?;

    if head.len() >= 12 && &head[4..8] == b"ftyp" && &head[8..12] == b"crx " {
        return canon_cr3(file).map(Some);
    }
    if head.starts_with(RAF_MAGIC) {
        return fujifilm_raf(file).map(Some);
    }
    // A Canon CRW is a CIFF heap behind an `II` head, no TIFF: a maker
    // not read, never a damaged one.
    if head.get(6..14) == Some(&b"HEAPCCDR"[..]) {
        return Ok(None);
    }
    if head.starts_with(b"II") || head.starts_with(b"MM") {
        let mut tiff = Tiff::new(file)?;
        let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
        let make = find(&ifd0, TAG_MAKE)
            .and_then(|f| tiff.ascii(&f))
            .unwrap_or_default();
        let maker = Maker::from_make(&make);
        let note = |tiff: &mut Tiff<_>| maker_note(tiff, &ifd0, endian);
        return Ok(Some(match maker {
            Maker::Other => return Ok(None),
            // Before the DNG's arm: a Hasselblad DNG is no body's own.
            Maker::Hasselblad => match hasselblad(&mut tiff, &ifd0, endian)? {
                Some(style) => style,
                None => return Ok(None),
            },
            // Before the DNG's arm too: an M11's DNG is the camera's own.
            Maker::Leica => leica(&mut tiff, &ifd0, endian)?,
            // And a GR's: it writes no other raw.
            Maker::Ricoh => match ricoh(&mut tiff, &ifd0, endian)? {
                Some(style) => style,
                None => return Ok(None),
            },
            // A DNG's preview is its converter's rendering, not the
            // camera's, so it has no style to fit even where the
            // maker note came along.
            _ if find(&ifd0, TAG_DNG_VERSION).is_some() => CameraStyle::bare(maker),
            Maker::Nikon => match note(&mut tiff)? {
                Some(note) => nikon_from_note(&mut tiff, &note)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Sony => match note(&mut tiff)? {
                Some(note) => sony_from_note(&mut tiff, &note)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Panasonic => match note(&mut tiff)? {
                Some(note) => panasonic_from_note(&mut tiff, &note)?,
                None => panasonic_from_jpeg(&mut tiff, &ifd0)?,
            },
            Maker::Olympus | Maker::OmDigital => match note(&mut tiff)? {
                Some(note) => olympus_from_note(&mut tiff, &note, maker)?,
                None => CameraStyle::bare(maker),
            },
            Maker::Canon | Maker::Fujifilm => CameraStyle::bare(maker),
        }));
    }
    Ok(None)
}

/// [`CameraStyle::read`] on bytes in memory, unguarded: for the fuzzer.
pub fn camera_style_bytes(bytes: &[u8]) -> Result<Option<CameraStyle>> {
    read_stream(Cursor::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::super::nikon::{NIKON_ACTIVE_D_LIGHTING, NIKON_PICTURE_CONTROL};
    use super::super::tests::{
        UNDEFINED, be_short, ifd_bytes_in, picture_control, raw_file, raw_file_with, read_bytes,
    };
    use super::*;

    #[test]
    fn a_file_that_is_no_raw_has_no_style() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(CameraStyle::read(&path).unwrap(), None);
    }

    /// A Canon CRW begins `II` as a TIFF does but is a CIFF heap: no
    /// style, and no error the index would warn of on every one.
    #[test]
    fn a_crw_has_no_style_and_no_error() {
        let mut crw = b"II\x1a\0\0\0HEAPCCDR\x01\0\x02\0".to_vec();
        crw.resize(64, 0);
        assert_eq!(read_stream(Cursor::new(&crw)).unwrap(), None);
        // A head too short to say is read as before.
        assert!(read_stream(Cursor::new(b"II\x1a\0\0\0HEAP")).is_err());
    }

    #[test]
    fn makers_from_make_strings() {
        assert_eq!(Maker::from_make("Canon"), Maker::Canon);
        assert_eq!(Maker::from_make("NIKON CORPORATION"), Maker::Nikon);
        assert_eq!(Maker::from_make("SONY"), Maker::Sony);
        assert_eq!(Maker::from_make("Panasonic"), Maker::Panasonic);
        assert_eq!(Maker::from_make("FUJIFILM"), Maker::Fujifilm);
        assert_eq!(Maker::from_make("OLYMPUS IMAGING CORP."), Maker::Olympus);
        assert_eq!(Maker::from_make("OLYMPUS CORPORATION"), Maker::Olympus);
        assert_eq!(Maker::from_make("OLYMPUS OPTICAL CO.,LTD"), Maker::Olympus);
        assert_eq!(
            Maker::from_make("OM Digital Solutions   "),
            Maker::OmDigital
        );
        assert_eq!(
            Maker::from_make("RICOH IMAGING COMPANY, LTD."),
            Maker::Ricoh
        );
        assert_eq!(Maker::from_make("Hasselblad"), Maker::Hasselblad);
        assert_eq!(Maker::from_make("Leica Camera AG"), Maker::Leica);
    }

    #[test]
    fn a_dng_keeps_its_maker_and_has_no_style() {
        let note = |_| {
            let pc = picture_control("0310", "NEUTRAL", "NEUTRAL", 0x80, 0x80);
            let mut note = b"Nikon\0\x02\x10\0\0MM\0*".to_vec();
            note.extend_from_slice(&8u32.to_be_bytes());
            note.extend(ifd_bytes_in(
                8,
                &[
                    (NIKON_PICTURE_CONTROL, UNDEFINED, pc.len() as u32, pc),
                    be_short(NIKON_ACTIVE_D_LIGHTING, 0),
                ],
                true,
            ));
            note
        };
        let nef = read_bytes(raw_file("NIKON CORPORATION", note))
            .unwrap()
            .unwrap();
        assert!(nef.is_fixed());
        let dng = raw_file_with(
            "NIKON CORPORATION",
            &[(TAG_DNG_VERSION, 1, 4, vec![1, 6, 0, 0])],
            note,
        );
        assert_eq!(
            read_bytes(dng).unwrap(),
            Some(CameraStyle::bare(Maker::Nikon))
        );
    }
}
