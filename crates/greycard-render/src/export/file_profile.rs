//! An export space loaded from an ICC profile file: an RGB matrix
//! profile, three colorants and a curve a channel, read through lcms
//! and kept as the matrix from the working space and each curve's
//! inverse. A profile built of tables (A2B or B2A), one that is not
//! RGB, or one whose curves do not rise is refused with the reason.
//!
//! The file is untrusted: it is read no larger than [`MAX_BYTES`],
//! parsed by lcms alone, and its description is used for nothing but
//! a label, cut short and stripped of control characters. The bytes
//! embedded in an export are the file's own, as read.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use greycard_core::color::{Matrix3, WORKING_SPACE, srgb_decode};

/// The largest profile file read. A matrix profile is a few kilobytes;
/// one with long sampled curves a few hundred.
pub const MAX_BYTES: u64 = 16 << 20;

/// The longest description shown, in characters.
const DESCRIPTION_CHARS: usize = 64;

/// Steps of each curve's inverse table, over the fourth root of the
/// finish's sRGB-encoded value (see [`FileProfile::recode`]).
const STEPS: usize = 4096;

/// Why a file cannot be exported to. The words are the log's, and the
/// export's reason when a sheet names a file that no longer serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Not there, or not readable.
    Unreadable(String),
    /// Not a whole path: one read against wherever the program runs
    /// could be any file.
    NotAbsolute,
    /// There, but not a plain file: a folder, a pipe, a device.
    NotAFile,
    /// Over [`MAX_BYTES`].
    TooLarge(u64),
    /// lcms does not take it for a profile.
    NotAProfile,
    /// Its header or tag table do not fit the file: cut short, or
    /// claiming more than it holds.
    Malformed(&'static str),
    /// Its data is not RGB: CMYK, grey, or another.
    NotRgb(String),
    /// Not a display or color space profile: a printer's, a scanner's,
    /// a link.
    Class(String),
    /// Tables, which this export does not read.
    Tables,
    /// No colorants, or no curve for some channel.
    NoMatrix,
    /// A channel's curve does not rise from black to white.
    Curve(&'static str),
    /// The colorants do not span a color space.
    Singular,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Unreadable(why) => write!(f, "it could not be read: {why}"),
            Refused::NotAbsolute => write!(f, "it is not named by a whole path"),
            Refused::NotAFile => write!(f, "it is not a plain file"),
            Refused::Malformed(what) => write!(f, "it is not a whole profile: {what}"),
            Refused::TooLarge(n) => write!(
                f,
                "it is {n} bytes, over the {} MB a profile may be",
                MAX_BYTES >> 20
            ),
            Refused::NotAProfile => write!(f, "it is not an ICC profile"),
            Refused::NotRgb(what) => write!(f, "it is a {what} profile, not an RGB one"),
            Refused::Class(what) => write!(
                f,
                "it is a {what} profile, not a display or color space one"
            ),
            Refused::Tables => write!(
                f,
                "it is built of tables (A2B or B2A), and only matrix profiles are exported to"
            ),
            Refused::NoMatrix => write!(f, "it has no colorants and curves"),
            Refused::Curve(channel) => write!(f, "its {channel} curve does not rise"),
            Refused::Singular => write!(f, "its colorants do not make a color space"),
        }
    }
}

impl std::error::Error for Refused {}

/// A matrix profile read from a file, ready to export to.
pub struct FileProfile {
    path: PathBuf,
    bytes: Vec<u8>,
    description: String,
    /// The working space to the profile's linear RGB, relative
    /// colorimetric: through the connection space's D50, the working
    /// white adapted to it by Bradford as lcms adapts it.
    matrix: Matrix3,
    /// Each channel's inverse curve, `STEPS + 1` values over the
    /// fourth root of the finish's encoded value.
    curves: [Box<[f32]>; 3],
    /// The profile the viewport's display table reads the finish's
    /// values through: the colorants under the sRGB curve, built once.
    finish: std::sync::OnceLock<Vec<u8>>,
}

impl std::fmt::Debug for FileProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileProfile")
            .field("path", &self.path)
            .field("description", &self.description)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// The same file, the same bytes; and so the same profile, which lets
/// a shared one be compared by its pointer first.
impl Eq for FileProfile {}

/// The same file, the same bytes.
impl PartialEq for FileProfile {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.bytes == other.bytes
    }
}

/// Profiles read this run, by path, with the length and time of the
/// file they were read from: the sheet is made into settings often
/// (each describe of a queued export), and a file read once serves
/// until it changes.
type Read = (u64, Option<std::time::SystemTime>, Arc<FileProfile>);
static READ: Mutex<Vec<(PathBuf, Read)>> = Mutex::new(Vec::new());

impl FileProfile {
    /// The profile at `path`, read and checked, or why not.
    ///
    /// Only a plain file is opened, its links followed: a pipe or a
    /// device would hold the caller, the window, until something wrote
    /// to it. The cache is locked only to look up and to keep, so a
    /// slow read holds up no other.
    pub fn load(path: &Path) -> Result<Arc<FileProfile>, Refused> {
        if !path.is_absolute() {
            return Err(Refused::NotAbsolute);
        }
        let meta = std::fs::metadata(path).map_err(|e| Refused::Unreadable(e.to_string()))?;
        if !meta.is_file() {
            return Err(Refused::NotAFile);
        }
        if meta.len() > MAX_BYTES {
            return Err(Refused::TooLarge(meta.len()));
        }
        let stamp = (meta.len(), meta.modified().ok());
        let cached = READ
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(p, (len, at, _))| p == path && (*len, *at) == stamp)
            .map(|(_, (_, _, p))| p.clone());
        if let Some(p) = cached {
            return Ok(p);
        }
        // No more than the cap, whatever the file has grown to since;
        // and still a plain file once open, should it have been swapped
        // for something else since it was looked at.
        use std::io::Read as _;
        let mut bytes = Vec::new();
        let file = std::fs::File::open(path).map_err(|e| Refused::Unreadable(e.to_string()))?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(Refused::NotAFile);
        }
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| Refused::Unreadable(e.to_string()))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Refused::TooLarge(bytes.len() as u64));
        }
        let profile = Arc::new(Self::from_bytes(path, bytes)?);
        let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
        read.retain(|(p, _)| p != path);
        // A handful at most: the remembered and the presets'.
        if read.len() >= 16 {
            read.remove(0);
        }
        read.push((path.to_path_buf(), (stamp.0, stamp.1, profile.clone())));
        Ok(profile)
    }

    /// The profile in `bytes`, said to be from `path`.
    pub fn from_bytes(path: &Path, bytes: Vec<u8>) -> Result<FileProfile, Refused> {
        use lcms2::TagSignature as T;
        use lcms2::{ColorSpaceSignature, InfoType, Locale, Profile, ProfileClassSignature, Tag};
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Refused::TooLarge(bytes.len() as u64));
        }
        // The file is embedded as it is, so it has to be whole: lcms
        // reads past a short or padded one and takes it.
        whole(&bytes)?;
        let profile = Profile::new_icc(&bytes).map_err(|_| Refused::NotAProfile)?;
        match profile.color_space() {
            ColorSpaceSignature::RgbData => {}
            ColorSpaceSignature::CmykData => return Err(Refused::NotRgb("CMYK".into())),
            ColorSpaceSignature::GrayData => return Err(Refused::NotRgb("grey".into())),
            ColorSpaceSignature::LabData => return Err(Refused::NotRgb("Lab".into())),
            other => return Err(Refused::NotRgb(format!("{other:?}"))),
        }
        match profile.device_class() {
            ProfileClassSignature::DisplayClass | ProfileClassSignature::ColorSpaceClass => {}
            other => return Err(Refused::Class(class_name(other))),
        }
        // A table beside the matrix is what lcms would read, so a
        // profile holding one is refused whatever else it holds.
        let tables = [
            T::AToB0Tag,
            T::AToB1Tag,
            T::AToB2Tag,
            T::BToA0Tag,
            T::BToA1Tag,
            T::BToA2Tag,
            T::DToB0Tag,
            T::DToB1Tag,
            T::DToB2Tag,
            T::DToB3Tag,
            T::BToD0Tag,
            T::BToD1Tag,
            T::BToD2Tag,
            T::BToD3Tag,
        ];
        if tables.iter().any(|t| profile.has_tag(*t)) {
            return Err(Refused::Tables);
        }
        if profile.pcs() != ColorSpaceSignature::XYZData || !profile.is_matrix_shaper() {
            return Err(Refused::NoMatrix);
        }
        let colorant = |sig| match profile.read_tag(sig) {
            Tag::CIEXYZ(xyz) => Ok([xyz.X, xyz.Y, xyz.Z]),
            _ => Err(Refused::NoMatrix),
        };
        let columns = [
            colorant(T::RedColorantTag)?,
            colorant(T::GreenColorantTag)?,
            colorant(T::BlueColorantTag)?,
        ];
        let to_pcs: [[f64; 3]; 3] = std::array::from_fn(|r| columns.map(|c| c[r]));
        let from_pcs = invert(to_pcs).ok_or(Refused::Singular)?;
        let working = working_to_pcs();
        let matrix: Matrix3 = std::array::from_fn(|r| {
            std::array::from_fn(|c| {
                (0..3).map(|k| from_pcs[r][k] * working[k][c]).sum::<f64>() as f32
            })
        });
        if matrix.iter().flatten().any(|v| !v.is_finite()) {
            return Err(Refused::Singular);
        }
        let mut curves: [Box<[f32]>; 3] = Default::default();
        for (k, (sig, channel)) in [
            (T::RedTRCTag, "red"),
            (T::GreenTRCTag, "green"),
            (T::BlueTRCTag, "blue"),
        ]
        .into_iter()
        .enumerate()
        {
            let Tag::ToneCurve(curve) = profile.read_tag(sig) else {
                return Err(Refused::NoMatrix);
            };
            curves[k] = inverse_table(|y| curve.eval(y)).ok_or(Refused::Curve(channel))?;
        }
        let description = shown(profile.info(InfoType::Description, Locale::none()), path);
        Ok(FileProfile {
            path: path.to_path_buf(),
            bytes,
            description,
            matrix,
            curves,
            finish: std::sync::OnceLock::new(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file's bytes, as read: what an export embeds.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Its description, for a label and nothing else.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The working space to this one, linear, rows.
    pub fn matrix(&self) -> Matrix3 {
        self.matrix
    }

    /// The profile of the encoding the finish hands the viewport's
    /// display table, as [`super::Space::finish_icc`] is for a space
    /// of ours: this profile's colorants under the sRGB curve, the
    /// colors its file's values hold through its own curves.
    pub fn finish_icc(&self) -> anyhow::Result<Vec<u8>> {
        if let Some(bytes) = self.finish.get() {
            return Ok(bytes.clone());
        }
        use lcms2::{
            ColorSpaceSignature, Profile, ProfileClassSignature, Tag, TagSignature as T, ToneCurve,
        };
        let own = Profile::new_icc(&self.bytes)
            .map_err(|e| anyhow::anyhow!("reading {}: {e}", self.path.display()))?;
        let mut view = Profile::new_placeholder();
        view.set_version(4.3);
        view.set_device_class(ProfileClassSignature::DisplayClass);
        view.set_color_space(ColorSpaceSignature::RgbData);
        view.set_pcs(ColorSpaceSignature::XYZData);
        let srgb =
            ToneCurve::new_parametric(4, &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045])
                .map_err(|e| anyhow::anyhow!("the sRGB curve: {e}"))?;
        let mut written = vec![view.write_tag(T::MediaWhitePointTag, Tag::CIEXYZ(&super::PCS_D50))];
        for sig in [T::RedColorantTag, T::GreenColorantTag, T::BlueColorantTag] {
            let Tag::CIEXYZ(xyz) = own.read_tag(sig) else {
                anyhow::bail!("{} has no {sig:?}", self.path.display());
            };
            let xyz = *xyz;
            written.push(view.write_tag(sig, Tag::CIEXYZ(&xyz)));
        }
        for sig in [T::RedTRCTag, T::GreenTRCTag, T::BlueTRCTag] {
            written.push(view.write_tag(sig, Tag::ToneCurve(&srgb)));
        }
        anyhow::ensure!(written.iter().all(|w| *w), "writing the viewport's profile");
        let bytes = view
            .icc()
            .map_err(|e| anyhow::anyhow!("writing the viewport's profile: {e}"))?;
        Ok(self.finish.get_or_init(|| bytes).clone())
    }

    /// A channel's value the finish encoded with the sRGB curve,
    /// recoded with the profile's own curve for that channel.
    ///
    /// Each inverse is tabulated over the fourth root of the encoded
    /// value, where a power curve's infinite slope at black is a gentle
    /// one, and read between steps in a line.
    pub fn recode(&self, channel: usize, v: f32) -> f32 {
        let t = v.clamp(0.0, 1.0).sqrt().sqrt() * STEPS as f32;
        let i = (t as usize).min(STEPS - 1);
        let f = t - i as f32;
        let table = &self.curves[channel];
        table[i] + (table[i + 1] - table[i]) * f
    }
}

/// The working space to the connection space, as lcms has it for a
/// profile of the working space's primaries and white: its colorants,
/// D65 adapted to D50 by Bradford. Columns are the primaries.
fn working_to_pcs() -> [[f64; 3]; 3] {
    static BUILT: std::sync::OnceLock<[[f64; 3]; 3]> = std::sync::OnceLock::new();
    *BUILT.get_or_init(|| {
        use lcms2::{CIExyY, CIExyYTRIPLE, Profile, Tag, TagSignature as T, ToneCurve};
        let s = WORKING_SPACE;
        let point = |x: f64, y: f64| CIExyY { x, y, Y: 1.0 };
        let linear = ToneCurve::new(1.0);
        let profile = Profile::new_rgb(
            &point(s.white.x, s.white.y),
            &CIExyYTRIPLE {
                Red: point(s.red.x, s.red.y),
                Green: point(s.green.x, s.green.y),
                Blue: point(s.blue.x, s.blue.y),
            },
            &[&linear, &linear, &linear],
        )
        .expect("lcms builds the working space's profile");
        let column = |sig| match profile.read_tag(sig) {
            Tag::CIEXYZ(xyz) => [xyz.X, xyz.Y, xyz.Z],
            _ => unreachable!("lcms writes the colorants it builds"),
        };
        let columns = [
            column(T::RedColorantTag),
            column(T::GreenColorantTag),
            column(T::BlueColorantTag),
        ];
        std::array::from_fn(|r| columns.map(|c| c[r]))
    })
}

fn invert(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let d = 1.0 / det;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * d,
        ],
    ])
}

/// The inverse of a curve from encoded values to linear light, `curve`,
/// tabulated as [`FileProfile::recode`] reads it: at each step `t`,
/// the encoded value whose light is that of the finish's sRGB value
/// `t⁴`. Found by halving on the curve itself, so a sampled curve's
/// inverse is as exact as a parametric one's. None for a curve that
/// does not rise from its black to its white, or gives no number.
///
/// A measured curve may dip a hair where it should hold level: a dip
/// of no more than [`DIP`] is taken, and the inverse is the running
/// maximum's, the curve held at the highest it has reached.
fn inverse_table(curve: impl Fn(f32) -> f32) -> Option<Box<[f32]>> {
    let (lo, hi) = (curve(0.0), curve(1.0));
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return None;
    }
    // Rising throughout, to the table's own resolution, but for a
    // dip: a curve that turns back further has no inverse.
    const SAMPLES: usize = 1024;
    let mut most = Vec::with_capacity(SAMPLES + 1);
    let mut top = lo;
    most.push(top);
    for i in 1..=SAMPLES {
        let v = curve(i as f32 / SAMPLES as f32);
        if !v.is_finite() || v < top - DIP {
            return None;
        }
        top = top.max(v);
        most.push(top);
    }
    // The running maximum: the curve, or the highest a sample before
    // it reached.
    let curve = |y: f32| -> f32 {
        let below = (y * SAMPLES as f32).floor().clamp(0.0, SAMPLES as f32) as usize;
        curve(y).max(most[below])
    };
    let solve = |light: f32| -> f32 {
        if light <= lo {
            return 0.0;
        }
        if light >= hi {
            return 1.0;
        }
        let (mut a, mut b) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let m = 0.5 * (a + b);
            if curve(m) < light {
                a = m;
            } else {
                b = m;
            }
        }
        0.5 * (a + b)
    };
    let mut table: Vec<f32> = (0..=STEPS)
        .map(|i| {
            let t = i as f32 / STEPS as f32;
            solve(srgb_decode(t * t * t * t))
        })
        .collect();
    // Never down, as the light it is read for never goes down.
    for i in 1..table.len() {
        table[i] = table[i].max(table[i - 1]);
    }
    Some(table.into_boxed_slice())
}

/// The deepest dip a curve may take and still be read as rising: two
/// steps of a 16-bit table.
const DIP: f32 = 2.0 / 65535.0;

/// What a profile's description shows as: its own words, control
/// characters dropped and cut to [`DESCRIPTION_CHARS`], else the file's
/// name cut alike.
fn shown(description: Option<String>, path: &Path) -> String {
    let clean = |s: &str| -> String {
        let s: String = s
            .chars()
            .filter(|c| !unseen(*c))
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.chars().count() > DESCRIPTION_CHARS {
            let mut cut: String = s.chars().take(DESCRIPTION_CHARS - 1).collect();
            cut.push('\u{2026}');
            cut
        } else {
            s
        }
    };
    let own = description.as_deref().map(clean).unwrap_or_default();
    if !own.is_empty() {
        return own;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    clean(&name)
}

/// A character that changes how a label reads without being seen: a
/// direction override or isolate, a zero-width one, a soft hyphen, a
/// byte order mark. Dropped from a description, so its words show as
/// they are stored.
fn unseen(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Whether `bytes` are a whole profile, as its header and tag table
/// say: the size the header gives is the file's, the signature is
/// there, and every tag lies inside the file, past the table.
fn whole(bytes: &[u8]) -> Result<(), Refused> {
    let u32_at = |at: usize| -> Option<usize> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if bytes.get(36..40) != Some(&b"acsp"[..]) {
        return Err(Refused::NotAProfile);
    }
    if bytes.len() < 132 {
        return Err(Refused::Malformed("shorter than a profile's header"));
    }
    if u32_at(0) != Some(bytes.len()) {
        return Err(Refused::Malformed("its header gives another size"));
    }
    let count = u32_at(128).unwrap_or(0);
    let table_end = count
        .checked_mul(12)
        .and_then(|n| n.checked_add(132))
        .filter(|end| *end <= bytes.len())
        .ok_or(Refused::Malformed("its tag table runs past its end"))?;
    for at in (132..table_end).step_by(12) {
        let (offset, size) = (u32_at(at + 4).unwrap_or(0), u32_at(at + 8).unwrap_or(0));
        let inside = offset >= table_end
            && offset
                .checked_add(size)
                .is_some_and(|end| end <= bytes.len());
        if !inside {
            return Err(Refused::Malformed("a tag lies outside it"));
        }
    }
    Ok(())
}

fn class_name(class: lcms2::ProfileClassSignature) -> String {
    use lcms2::ProfileClassSignature as C;
    match class {
        C::InputClass => "scanner or camera".into(),
        C::OutputClass => "printer".into(),
        C::LinkClass => "device link".into(),
        C::AbstractClass => "abstract".into(),
        C::NamedColorClass => "named color".into(),
        other => format!("{other:?}"),
    }
}
