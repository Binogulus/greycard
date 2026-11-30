//! Film grain: a noise over the frame as shown, in the frame's own
//! units so a size looks the same at any size of export, laid on the
//! finished picture as luminance, weighted towards the midtones and
//! upper midtones, as a scanned negative shows it. Value noise on a
//! lattice from an integer hash, so the shader and the export draw
//! the same grain to the bit of the hash.

use serde::{Deserialize, Serialize};

/// The crystal's shape, as film has it: cubic grains are the classic
/// ones, coarse and clumpy; tabular ones are flat, finer and more
/// even for their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Cubic,
    Tabular,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Cubic, Kind::Tabular];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Cubic => "Cubic",
            Kind::Tabular => "Tabular",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    /// What the crystals are like. The shader's `grain_at` has these
    /// too.
    pub fn character(self) -> Character {
        match self {
            // Large, of every size and strength, lumpy, dyed.
            Kind::Cubic => Character {
                radius: 0.2,
                spread: 0.3,
                floor: 0.0,
                tint: 0.3,
                norm: 1.0,
                order: 1.0,
            },
            // Smaller, alike, even, lightly dyed.
            Kind::Tabular => Character {
                radius: 0.14,
                spread: 0.06,
                floor: 0.6,
                tint: 0.15,
                norm: 2.2,
                order: 0.0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grain {
    /// The section's switch.
    pub enabled: bool,
    /// How much, 0 to [`AMOUNT_MAX`]: 1 is the full grain the section
    /// has always had, 2 twice it.
    pub amount: f32,
    /// The grain's cell, thousandths of the frame's width.
    pub size: f32,
    /// How even the grain is, 0 to 1 (the panel shows 0 to 100). At
    /// [`ROUGHNESS`], the default, the grain as it has always been; under
    /// it the crystals grow alike in size and strength, an even sheen;
    /// over it they gather in clumps and larger ones join them
    /// ([`Grain::rough`]). Left out of a state at its default, so a state
    /// from before it reads, writes, and is keyed as it was.
    #[serde(skip_serializing_if = "at_default_roughness")]
    pub roughness: f32,
    #[serde(deserialize_with = "crate::meta::newer_loose")]
    pub kind: Kind,
}

/// The Amount's ceiling: twice the full grain of the first builds,
/// whose 0 to 1 it continues on the same law.
pub const AMOUNT_MAX: f32 = 2.0;

/// The default Roughness: the grain as it was before it had one.
pub const ROUGHNESS: f32 = 0.5;

fn at_default_roughness(r: &f32) -> bool {
    *r == ROUGHNESS
}

impl Default for Grain {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 0.0,
            size: 0.5,
            roughness: ROUGHNESS,
            kind: Kind::Cubic,
        }
    }
}

/// A mask's Grain: an Amount in the picture's own units, -1 to 1 (the
/// panel shows ±100), added to the picture's Amount under the mask's
/// weight. -1 takes away 100% of the picture's grain: all of it up to
/// 100%, half of it at 200%; +1 adds a full 100% on top of it; with the picture's at 0% (or
/// its switch off), +0.5 grains at 50% inside the mask alone. Always at
/// the picture's Size and kind, and one field over the frame: the mask
/// changes how strong it is, and never draws a second one. Read only on
/// a mask's look. Left out of a sidecar at its default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalGrain {
    /// The section's switch: off, the share stays set and does nothing.
    pub enabled: bool,
    /// The share, -1 to 1.
    pub amount: f32,
}

impl Default for LocalGrain {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 0.0,
        }
    }
}

impl LocalGrain {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The share that acts: none while the switch is off, held to the
    /// slider's ends.
    pub fn acting(&self) -> f32 {
        if self.enabled {
            self.amount.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

impl Grain {
    /// The picture's own Amount as it acts, 0 to [`AMOUNT_MAX`]: none
    /// while its switch is off.
    pub fn acting(&self) -> f32 {
        if self.enabled {
            self.amount.clamp(0.0, AMOUNT_MAX)
        } else {
            0.0
        }
    }

    /// The grain the frame's one field is drawn at, and the picture's
    /// acting Amount `a` ([`Self::acting`]), which [`scale`] reads: the
    /// picture's grain where `a` is over zero; otherwise, where a mask
    /// adds some (`masks_add`, as the render crate's
    /// `finish::grain_drawn` finds), the picture's Size and kind at a
    /// full Amount; none where nothing can grain.
    pub fn drawn(&self, masks_add: bool) -> Option<(Grain, f32)> {
        let a = self.acting();
        if a > 0.0 {
            Some((*self, a))
        } else if masks_add {
            Some((
                Grain {
                    enabled: true,
                    amount: 1.0,
                    ..*self
                },
                0.0,
            ))
        } else {
            None
        }
    }
}

/// A pixel's strength of the drawn grain ([`Grain::drawn`]), as a
/// factor on it: the amount there is `max(a + k, 0)`, with `a` the
/// picture's acting Amount and `k` the masks' Amounts summed by their
/// weights, held to -1 to 1. The field is drawn at `a` where that is
/// over zero, so the factor is `max(a + k, 0) / a`, and exactly 1 at
/// `k` of zero, the picture as it was to the bit; at a full Amount
/// otherwise, so the factor is `max(k, 0)`. Continuous in `a` and `k`
/// both: as `a` falls to zero the grain is `a + k` of a full field
/// either way. The shader's `grain_share` is this.
#[inline]
pub fn scale(a: f32, k: f32) -> f32 {
    let k = k.clamp(-1.0, 1.0);
    if a > 0.0 {
        if k == 0.0 { 1.0 } else { (a + k).max(0.0) / a }
    } else {
        k.max(0.0)
    }
}

/// What a full amount adds at the weighting's peak (`GRAIN_PEAK`) to
/// an encoded value; the shadows and highlights keep a little over
/// half of that. Unchanged since the shadow-weighted curve, so an
/// edit's `Amount` still means about what it did in the midtones.
pub const GRAIN_SCALE: f32 = 0.12;

/// Where the tonal weighting peaks: a touch above mid grey, where a
/// face or a bright sky sits.
const GRAIN_PEAK: f32 = 0.6;

/// The peak's height, a fraction of `GRAIN_SCALE`: close to what the
/// old shadow-weighted curve gave at mid grey, so an edit's `Amount`
/// reads about the same there even though the curve's shape has
/// moved.
const GRAIN_PEAK_WEIGHT: f32 = 0.8;

/// The floor at the shadow and highlight ends, a fraction of the
/// peak: never under half, so a sky or a bright face still shows
/// grain, and deep shadow keeps some too.
const GRAIN_FLOOR: f32 = 0.55;

/// A hash of a lattice point and a seed to 32 bits. The shader's
/// `grain_hash` is this, so the two must change together.
pub fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    h
}

/// The finest lattice's pitch, thousandths of the frame's width: the
/// smallest size, where every crystal has its home.
pub const BASE: f32 = 0.1;

/// A crystal: its home in the finest lattice (base cell and slot) and
/// what its hash says of it: its place in that cell (0 to 1 each way),
/// its radius (0 to 1), its strength (-1 to 1) and its dye tints (-1
/// to 1), all from one hash's bits.
#[inline]
fn crystal(base: (u32, u32), slot: u32) -> (f32, f32, f32, f32, f32, f32) {
    let h = hash(base.0, base.1, slot + 1);
    let ox = (h & 0x3f) as f32 / 63.0;
    let oy = ((h >> 6) & 0x3f) as f32 / 63.0;
    let r = ((h >> 12) & 0x1f) as f32 / 31.0;
    let amp = ((h >> 17) & 0x7f) as f32 / 127.0 * 2.0 - 1.0;
    let t1 = ((h >> 24) & 0xf) as f32 / 15.0 * 2.0 - 1.0;
    let t2 = ((h >> 28) & 0xf) as f32 / 15.0 * 2.0 - 1.0;
    (ox, oy, r, amp, t1, t2)
}

/// Which of a cell's four candidates stands for it one level up.
#[inline]
fn pick(level: u32, cell: (u32, u32)) -> u32 {
    hash(cell.0, cell.1, 0x100 + level) & 3
}

/// Candidate `d` of the cell at `level`: at the base its slot `d`;
/// above, the pick of child `d`, followed down to its home. The
/// crystal's home cell and slot.
#[inline]
fn candidate(level: u32, cell: (u32, u32), d: u32) -> ((u32, u32), u32) {
    if level == 0 {
        return (cell, d);
    }
    let mut cell = (2 * cell.0 + (d & 1), 2 * cell.1 + (d >> 1));
    let mut level = level - 1;
    while level > 0 {
        let c = pick(level, cell);
        cell = (2 * cell.0 + (c & 1), 2 * cell.1 + (c >> 1));
        level -= 1;
    }
    (cell, pick(0, cell))
}

impl Grain {
    pub fn is_off(&self) -> bool {
        !self.enabled || self.amount <= 0.0
    }

    /// The lattice for the size: its level above the base, and how far
    /// through that level's octave the size is (1 to 2).
    pub fn level(&self) -> (u32, f32) {
        let ratio = self.size.max(BASE) / BASE;
        let level = ratio.log2().floor().max(0.0);
        (level as u32, ratio / 2f32.powf(level))
    }

    /// The grain at (u, v), fractions of a frame `aspect` (width over
    /// height) wide, per channel, about -amount to amount: the
    /// crystals of the cell and its eight neighbors at the size's
    /// level, each a soft bump of its own radius and strength, summed,
    /// tinted a little by their dyes. A crystal keeps its home whatever
    /// the size; the size grows its radius through the octave while
    /// the three of four a coarser cell will not keep fade, so the
    /// coverage holds and nothing moves. The shader's `grain_at` is
    /// this.
    ///
    /// Away from the default Roughness ([`Self::rough`]) the crystals
    /// are drawn more alike and in order, or gather into clusters; at
    /// the default neither runs, and the grain is what it was to the
    /// bit.
    pub fn at(&self, u: f32, v: f32, aspect: f32) -> [f32; 3] {
        let (level, f) = self.level();
        // In base cells, kept off zero by more than the coarsest
        // pitch's neighborhood, so the lattice indices stay whole.
        let base_cell = BASE / 1000.0;
        let (x, y) = (u / base_cell + 64.0, v / aspect / base_cell + 64.0);
        let c = self.kind.character();
        let rough = self.rough();
        let mut sum = field(level, f, x, y, &c, &rough);
        if rough.norm != 1.0 {
            sum = sum.map(|s| s * rough.norm);
        }
        let a = self.amount.clamp(0.0, AMOUNT_MAX) * c.norm;
        sum.map(|s| a * s)
    }

    /// What the Roughness asks of the field, which the shader takes in
    /// two vec4s ([`Rough::shader`]). With `d` the Roughness's way from
    /// its default, -1 to 1:
    ///
    /// - Under the default, the crystals are drawn alike and set in
    ///   order: each one's strength goes `-d` of the way to full and its
    ///   radius `-d` of the way to the middle of its kind's spread; and,
    ///   for cubic grain ([`Character::order`]), each is pulled
    ///   `0.4 (-d)` of the way to the middle of the quarter of its cell
    ///   it stands for, and the three of a cell's four that fade across
    ///   the octave fade `0.3 (-d)` further. At 0 the cubic field is an
    ///   even sheen of crystals alike, near their places in a lattice.
    /// - Over it, the crystals gather: a slow value noise `g`, eight of
    ///   the size's cells to its lattice, read at each crystal's place,
    ///   keeps a crystal with a chance of `1 - d (1 - g) / 4` (every one
    ///   where `g` is 1, half of them at most where it is -1), and makes
    ///   it `1 + 0.4 d g` times as strong. So the grain
    ///   is the same crystals, dense and strong in clusters, sparse and
    ///   faint between them, where they overlap into larger clumps.
    ///
    /// Each is scaled so its energy is the default's: the energy goes as
    /// the strength squared times the radius squared, times one plus
    /// three times the fading candidates' weight squared, times the
    /// kept crystals' mean squared strength, all of which have closed
    /// means. So the Amount means one amount at every Roughness, and
    /// the default's `d` of exactly zero runs none of it.
    pub fn rough(&self) -> Rough {
        let d = (self.roughness.clamp(0.0, 1.0) - ROUGHNESS) * 2.0;
        let mut out = Rough::default();
        if d < 0.0 {
            let c = self.kind.character();
            let even = -d;
            // A strength of `floor + (1 - floor) u`, u even over 0 to 1,
            // moved `even` of the way to 1: `1 - w v`, v even over 0 to 1.
            let strength = |e: f32| {
                let w = (1.0 - e) * (1.0 - c.floor);
                1.0 - w + w * w / 3.0
            };
            // A radius of `radius + spread r`, r moved `even` of the
            // way to a half: `a + b r`.
            let radius = |e: f32| {
                let a = c.radius + 0.5 * c.spread * e;
                let b = c.spread * (1.0 - e);
                a * a + a * b + b * b / 3.0
            };
            // A cell's four candidates, three at the fade's weight.
            let (_, f) = self.level();
            let fade = (4.0 / (f * f) - 1.0) / 3.0;
            out.fade = 1.0 - EVEN_FADE * c.order * even;
            let faded = |s: f32| 1.0 + 3.0 * (fade * s) * (fade * s);
            out.even = even;
            out.pull = EVEN_PULL * c.order * even;
            out.norm = ((strength(0.0) * radius(0.0) * faded(1.0))
                / (strength(even) * radius(even) * faded(out.fade)))
            .sqrt();
        } else if d > 0.0 {
            out.clump = d;
            out.clump_pitch = CLUMP_CELLS * self.size.max(BASE) / BASE;
            // Kept with a chance of `1 - k/2 + k g / 2`, k = 0.5 d, and
            // `1 + a g` as strong, a = 0.4 d: the mean of the product over
            // g, whose mean is 0 and mean square CLUMP_MEAN_SQUARE (its
            // odd moments vanish).
            let (a, k) = (CLUMP_STRENGTH * d, CLUMP_THIN * d);
            let kept = (1.0 - k / 2.0) * (1.0 + a * a * CLUMP_MEAN_SQUARE)
                + k / 2.0 * 2.0 * a * CLUMP_MEAN_SQUARE;
            out.norm = 1.0 / kept.sqrt();
        }
        out
    }
}

/// How far to the middle of its quarter of a cell a crystal is pulled
/// at Roughness 0: part of the way (at 0.7 tabular grain showed a
/// lattice).
const EVEN_PULL: f32 = 0.4;

/// How much further the fading candidates fade at Roughness 0.
const EVEN_FADE: f32 = 0.3;

/// How much stronger a crystal is in the thick of a cluster, and how
/// much fainter between, at full Roughness.
const CLUMP_STRENGTH: f32 = 0.4;

/// How many crystals the thinnest place between clusters loses at full
/// Roughness: half (at all of them the gaps were bald).
const CLUMP_THIN: f32 = 0.5;

/// The clusters' lattice, in cells of the size.
const CLUMP_CELLS: f32 = 8.0;

/// The mean square of the clumps' value noise: its lattice values even
/// over -1 to 1 (a third), times a smoothstep blend's mean of
/// `s² + (1 - s)²`, 26/35, in each direction.
const CLUMP_MEAN_SQUARE: f32 = (26.0 / 35.0) * (26.0 / 35.0) / 3.0;

/// The seed of the clumps' lattice, apart from every other hash's.
const CLUMP_SEED: u32 = 0x200;

/// The seed of a crystal's chance of being kept in a cluster, apart
/// from its own (`crystal`'s, one past its slot) and the picks'.
const KEEP_SEED: u32 = 0x300;

/// The clumps' slow value noise, -1 to 1, at (x, y) in cells of its
/// lattice: a hash at each corner, blended by a smoothstep. The shader's
/// `grain_clump` is this.
#[inline]
fn clump(x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (i, j) = (fx as u32, fy as u32);
    let (tx, ty) = (x - fx, y - fy);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let h = |i: u32, j: u32| (hash(i, j, CLUMP_SEED) >> 8) as f32 / 16_777_215.0 * 2.0 - 1.0;
    let top = h(i, j) + (h(i + 1, j) - h(i, j)) * sx;
    let bottom = h(i, j + 1) + (h(i + 1, j + 1) - h(i, j + 1)) * sx;
    top + (bottom - top) * sy
}

/// The crystals of the cell holding (x, y), in base cells, and its
/// eight neighbors at `level`, `f` of the way through its octave, summed
/// per channel ([`Grain::at`]), as the Roughness asks ([`Grain::rough`]):
/// at the default, none of its steps runs. The shader's `grain_field`
/// is this.
fn field(level: u32, f: f32, x: f32, y: f32, c: &Character, rough: &Rough) -> [f32; 3] {
    let pitch = 2f32.powi(level as i32);
    let (ix, iy) = (
        (x / pitch).floor().max(1.0) as u32,
        (y / pitch).floor().max(1.0) as u32,
    );
    // The unpicked candidates' weight: coverage held across the octave.
    let mut fade = (4.0 / (f * f) - 1.0) / 3.0;
    if rough.even > 0.0 {
        fade *= rough.fade;
    }
    let mut sum = [0.0f32; 3];
    for j in 0..3u32 {
        for i in 0..3u32 {
            let cell = (ix + i - 1, iy + j - 1);
            let kept = pick(level, cell);
            for d in 0..4u32 {
                let (home, slot) = candidate(level, cell, d);
                let (mut ox, mut oy, mut r, amp, t1, t2) = crystal(home, slot);
                let mut strength = c.floor + (1.0 - c.floor) * amp.abs();
                if rough.even > 0.0 {
                    r += rough.even * (0.5 - r);
                    strength += rough.even * (1.0 - strength);
                    // Towards the middle of the quarter of the cell it
                    // stands for, in its home cell's own terms.
                    let half = 0.5 * pitch;
                    let mid = (
                        (2 * cell.0 + (d & 1)) as f32 * half + 0.5 * half - home.0 as f32,
                        (2 * cell.1 + (d >> 1)) as f32 * half + 0.5 * half - home.1 as f32,
                    );
                    ox += rough.pull * (mid.0 - ox);
                    oy += rough.pull * (mid.1 - oy);
                }
                let radius = (c.radius + c.spread * r) * f * pitch;
                let (dx, dy) = (home.0 as f32 + ox - x, home.1 as f32 + oy - y);
                let q = (dx * dx + dy * dy) / (radius * radius);
                if q >= 1.0 {
                    continue;
                }
                if rough.clump > 0.0 {
                    // Where it stands in the clusters: kept by chance, and
                    // stronger in the thick of one.
                    let (px, py) = (home.0 as f32 + ox, home.1 as f32 + oy);
                    let g = clump(px / rough.clump_pitch, py / rough.clump_pitch);
                    let chance = 1.0 - CLUMP_THIN * rough.clump * (1.0 - g) * 0.5;
                    let v = (hash(home.0, home.1, KEEP_SEED + slot) >> 8) as f32 / 16_777_216.0;
                    if v >= chance {
                        continue;
                    }
                    strength *= 1.0 + CLUMP_STRENGTH * rough.clump * g;
                }
                let bump = (1.0 - q) * (1.0 - q);
                let strength = amp.signum() * strength;
                let weight = if d == kept { 1.0 } else { fade };
                let g = bump * strength * weight;
                sum[0] += g * (1.0 + c.tint * t1);
                sum[1] += g * (1.0 + c.tint * t2);
                sum[2] += g * (1.0 - c.tint * t1);
            }
        }
    }
    sum
}

/// What the Roughness asks of the field ([`Grain::rough`]): nothing at
/// the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rough {
    /// Under the default: how far the crystals are drawn alike, 0 to 1;
    /// how far each is pulled to its quarter's middle; and the factor
    /// on the fading candidates' weight.
    pub even: f32,
    pub pull: f32,
    pub fade: f32,
    /// Over it: how far the crystals gather, 0 to 1, and the clusters'
    /// lattice's pitch in base cells.
    pub clump: f32,
    pub clump_pitch: f32,
    /// The scale that keeps the energy the default's.
    pub norm: f32,
}

impl Default for Rough {
    fn default() -> Self {
        Self {
            even: 0.0,
            pull: 0.0,
            fade: 1.0,
            clump: 0.0,
            clump_pitch: 1.0,
            norm: 1.0,
        }
    }
}

impl Rough {
    /// For the shader's `grain2` and `grain3`: even, the pull, the
    /// fade's factor, the scale; the clumps' depth and pitch.
    pub fn shader(&self) -> [[f32; 4]; 2] {
        [
            [self.even, self.pull, self.fade, self.norm],
            [self.clump, self.clump_pitch, 0.0, 0.0],
        ]
    }
}

impl Grain {
    /// The grain's weight at an encoded luma: peaks at `GRAIN_PEAK`,
    /// in the midtones and upper midtones, and eases off towards both
    /// ends without going under half its peak. The shader's
    /// `grain_apply` has this same curve.
    ///
    /// A scanned negative is why: perceived grain is noise in density,
    /// and density is close to linear in log exposure only through the
    /// film's straight line, so encoded value (which bends that
    /// straight line towards black and white through the toe and
    /// shoulder) carries the most of that noise where the curve's
    /// slope is highest — the midtones and a stop or so over them,
    /// where a face or a clear sky sits — and less at either end: the
    /// toe, close to the film's base with little density left to vary,
    /// and the shoulder, compressing towards white. Grain never
    /// vanishes at either end, the way a print does not.
    fn weight(luma: f32) -> f32 {
        let l = luma.clamp(0.0, 1.0);
        // luma/peak to the 1.5, as `r * r.sqrt()` rather than `powf`:
        // the shader's `sqrt` is precise the way its general `pow` is
        // not, and the two must land on the same bit, pixel for pixel.
        let r = l / GRAIN_PEAK;
        let bump = r * r.sqrt() * ((1.0 - l) / (1.0 - GRAIN_PEAK));
        GRAIN_SCALE * GRAIN_PEAK_WEIGHT * (GRAIN_FLOOR + (1.0 - GRAIN_FLOOR) * bump)
    }

    /// An encoded output value with its grain: `noise` from `at`,
    /// scaled by `weight`'s tonal curve.
    pub fn apply(noise: [f32; 3], e: [f32; 3]) -> [f32; 3] {
        let luma = 0.2126 * e[0] + 0.7152 * e[1] + 0.0722 * e[2];
        let w = Self::weight(luma);
        [
            (e[0] + noise[0] * w).clamp(0.0, 1.0),
            (e[1] + noise[1] * w).clamp(0.0, 1.0),
            (e[2] + noise[2] * w).clamp(0.0, 1.0),
        ]
    }
}

/// What a kind's crystals are like: the smallest radius and the
/// spread above it (in cells of the size's lattice, at most half a
/// cell together, so the neighbors suffice), the least strength (0
/// every strength, 1 all the same), the dye tint, and the scale that
/// brings the sum to about the amount.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Character {
    pub radius: f32,
    pub spread: f32,
    pub floor: f32,
    pub tint: f32,
    pub norm: f32,
    /// How far Roughness under its default sets the crystals in order
    /// ([`Grain::rough`]): fully for cubic grain; not at all for
    /// tabular, whose small even crystals, set in order, stood apart as
    /// dots and lost a tenth of their energy.
    pub order: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mask's Amount adds to the picture's: the factor on the drawn
    /// field is one at none to the bit, nothing where the sum is under
    /// zero, the sum over the picture's where it grains and the masks'
    /// alone where it does not, held at the ends; and continuous as the
    /// picture's Amount falls through zero. The field is drawn at the
    /// picture's settings, at a full Amount where only the masks grain.
    #[test]
    fn a_masks_amount_adds_to_the_pictures() {
        assert_eq!(scale(0.4, 0.0), 1.0);
        assert_eq!(scale(0.7, -1.0), 0.0);
        assert_eq!(scale(0.4, 0.4), 2.0);
        assert_eq!(scale(0.4, -0.2), 0.5);
        assert_eq!(scale(0.4, 3.0), (0.4f32 + 1.0) / 0.4);
        assert_eq!(scale(0.0, 0.0), 0.0);
        assert_eq!(scale(0.0, -1.0), 0.0);
        assert_eq!(scale(0.0, 0.5), 0.5);
        assert_eq!(scale(0.0, 2.0), 1.0);
        // The amount laid on, a * factor (or the factor alone at a full
        // field), through a = 0 at a fixed k.
        let laid = |a: f32, k: f32| {
            if a > 0.0 {
                a * scale(a, k)
            } else {
                scale(a, k)
            }
        };
        for k in [-0.3f32, 0.0, 0.25, 1.0] {
            let mut last = laid(0.0, k);
            for i in 1..=200 {
                let a = i as f32 * 0.0005;
                let now = laid(a, k);
                assert!((now - last).abs() < 0.001, "k {k}, a {a}: {last} to {now}");
                assert!((now - (a + k).max(0.0)).abs() < 1e-6, "k {k}, a {a}");
                last = now;
            }
        }
        let picture = Grain {
            amount: 0.3,
            size: 1.2,
            kind: Kind::Tabular,
            ..Grain::default()
        };
        assert_eq!(picture.drawn(false), Some((picture, 0.3)));
        assert_eq!(picture.drawn(true), Some((picture, 0.3)));
        for off in [
            Grain {
                amount: 0.0,
                ..picture
            },
            Grain {
                enabled: false,
                ..picture
            },
        ] {
            assert_eq!(off.drawn(false), None);
            let (drawn, base) = off.drawn(true).unwrap();
            assert_eq!(base, 0.0);
            assert!(drawn.enabled && drawn.amount == 1.0);
            assert_eq!((drawn.size, drawn.kind), (1.2, Kind::Tabular));
        }
        let local = LocalGrain {
            enabled: false,
            amount: 0.5,
        };
        assert_eq!(local.acting(), 0.0);
        assert_eq!(
            LocalGrain {
                amount: 3.0,
                ..LocalGrain::default()
            }
            .acting(),
            1.0
        );
        assert!(LocalGrain::default().is_default());
    }

    /// The grain as it was drawn before it had a Roughness, kept here
    /// word for word, Amount held to 0 to 1 as it then was.
    fn before(g: &Grain, u: f32, v: f32, aspect: f32) -> [f32; 3] {
        let (level, f) = g.level();
        let pitch = 2f32.powi(level as i32);
        let base_cell = BASE / 1000.0;
        let (x, y) = (u / base_cell + 64.0, v / aspect / base_cell + 64.0);
        let (ix, iy) = (
            (x / pitch).floor().max(1.0) as u32,
            (y / pitch).floor().max(1.0) as u32,
        );
        let c = g.kind.character();
        let fade = (4.0 / (f * f) - 1.0) / 3.0;
        let mut sum = [0.0f32; 3];
        for j in 0..3u32 {
            for i in 0..3u32 {
                let cell = (ix + i - 1, iy + j - 1);
                let kept = pick(level, cell);
                for d in 0..4u32 {
                    let (home, slot) = candidate(level, cell, d);
                    let (ox, oy, r, amp, t1, t2) = crystal(home, slot);
                    let radius = (c.radius + c.spread * r) * f * pitch;
                    let (dx, dy) = (home.0 as f32 + ox - x, home.1 as f32 + oy - y);
                    let q = (dx * dx + dy * dy) / (radius * radius);
                    if q >= 1.0 {
                        continue;
                    }
                    let bump = (1.0 - q) * (1.0 - q);
                    let strength = amp.signum() * (c.floor + (1.0 - c.floor) * amp.abs());
                    let weight = if d == kept { 1.0 } else { fade };
                    let g = bump * strength * weight;
                    sum[0] += g * (1.0 + c.tint * t1);
                    sum[1] += g * (1.0 + c.tint * t2);
                    sum[2] += g * (1.0 - c.tint * t1);
                }
            }
        }
        let a = g.amount.clamp(0.0, 1.0) * c.norm;
        sum.map(|s| a * s)
    }

    /// At the default Roughness the grain is what it was to the bit,
    /// for both kinds, at every size and Amount up to 100%; 200% is
    /// twice 100% exactly, the same law continued.
    #[test]
    fn the_default_roughness_is_the_grain_as_it_was_and_200_is_twice_100() {
        for kind in Kind::ALL {
            for size in [0.1f32, 0.17, 0.5, 0.8, 1.3, 2.0] {
                for amount in [0.05f32, 0.3, 0.77, 1.0] {
                    let g = Grain {
                        amount,
                        size,
                        kind,
                        ..Grain::default()
                    };
                    assert_eq!(g.rough(), Rough::default());
                    for i in 0..400 {
                        let (u, v) = (0.0003 * i as f32 + 0.01, 0.37 - 0.0007 * i as f32);
                        assert_eq!(g.at(u, v, 1.5), before(&g, u, v, 1.5), "{kind:?} {size}");
                    }
                }
                let one = Grain {
                    amount: 1.0,
                    size,
                    kind,
                    ..Grain::default()
                };
                let two = Grain { amount: 2.0, ..one };
                for roughness in [0.0f32, 0.5, 1.0] {
                    let (one, two) = (Grain { roughness, ..one }, Grain { roughness, ..two });
                    for i in 0..100 {
                        let (u, v) = (0.0011 * i as f32, 0.2);
                        assert_eq!(two.at(u, v, 1.5), one.at(u, v, 1.5).map(|n| 2.0 * n));
                    }
                }
                assert_eq!(Grain { amount: 5.0, ..one }.at(0.2, 0.3, 1.5), two_at(&one));
            }
        }
        fn two_at(g: &Grain) -> [f32; 3] {
            Grain { amount: 2.0, ..*g }.at(0.2, 0.3, 1.5)
        }
        assert_eq!(
            Grain {
                amount: 3.0,
                ..Grain::default()
            }
            .acting(),
            AMOUNT_MAX
        );
    }

    /// The root mean square of the green channel over a patch `n`
    /// samples a side, a quarter of a cell of the size apart; the spread
    /// of its blocks' own (eight by eight samples, two cells) over their
    /// mean, how unevenly the grain lies; and its kurtosis, how far a few
    /// strong crystals stand out of the rest.
    fn energy(g: &Grain, n: usize) -> (f32, f32, f32) {
        let step = g.size / 1000.0 / 4.0;
        let mut field = vec![0.0f32; n * n];
        for j in 0..n {
            for i in 0..n {
                field[j * n + i] = g.at(0.1 + i as f32 * step, 0.2 + j as f32 * step, 1.5)[1];
            }
        }
        let count = (n * n) as f64;
        let ms = field.iter().map(|x| (x * x) as f64).sum::<f64>() / count;
        let fourth = field.iter().map(|x| (x * x * x * x) as f64).sum::<f64>() / count;
        let b = 8;
        let blocks: Vec<f64> = (0..n / b)
            .flat_map(|bj| (0..n / b).map(move |bi| (bi, bj)))
            .map(|(bi, bj)| {
                let mut s = 0.0f64;
                for j in 0..b {
                    for i in 0..b {
                        let x = field[(bj * b + j) * n + bi * b + i] as f64;
                        s += x * x;
                    }
                }
                (s / (b * b) as f64).sqrt()
            })
            .collect();
        let mean = blocks.iter().sum::<f64>() / blocks.len() as f64;
        let spread = (blocks.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>()
            / blocks.len() as f64)
            .sqrt();
        (
            ms.sqrt() as f32,
            (spread / mean) as f32,
            (fourth / (ms * ms)) as f32,
        )
    }

    /// Across the Roughness the grain's energy holds, so the Amount
    /// means one amount, for both kinds at small, middle, and large
    /// sizes; under the default the crystals are alike (a lower
    /// kurtosis, no few strong ones standing out), and over it the grain
    /// lies more and more unevenly.
    #[test]
    fn roughness_keeps_the_energy_and_moves_the_evenness() {
        for kind in Kind::ALL {
            for size in [0.2f32, 0.5, 1.6] {
                let at = |roughness: f32| {
                    energy(
                        &Grain {
                            amount: 1.0,
                            size,
                            roughness,
                            kind,
                            ..Grain::default()
                        },
                        400,
                    )
                };
                let (rms0, uneven0, kurt0) = at(ROUGHNESS);
                let mut last_uneven = 0.0;
                for r in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    let (rms, uneven, kurt) = at(r);
                    eprintln!(
                        "{kind:?} size {size} roughness {r}: rms {rms:.4} ({:.3}), \
                         uneven {uneven:.3}, kurtosis {kurt:.2}",
                        rms / rms0
                    );
                    assert!(
                        (rms / rms0 - 1.0).abs() < 0.08,
                        "{kind:?} {size} {r}: {rms} {rms0}"
                    );
                    if r >= ROUGHNESS {
                        assert!(uneven > last_uneven, "{kind:?} {size} {r}");
                        last_uneven = uneven;
                    }
                }
                let (_, rough, _) = at(1.0);
                assert!(rough > uneven0 * 1.5, "{kind:?} {size}: {rough} {uneven0}");
                let (_, smooth, alike) = at(0.0);
                if kind == Kind::Cubic {
                    assert!(alike < kurt0 * 0.8, "{kind:?} {size}: {alike} {kurt0}");
                    assert!(
                        smooth < uneven0 * 0.6,
                        "{kind:?} {size}: {smooth} {uneven0}"
                    );
                } else {
                    assert!(smooth < uneven0, "{kind:?} {size}: {smooth} {uneven0}");
                }
            }
        }
    }

    /// A Roughness at its default is left out of the file, so a state
    /// from before it is written as it was and keys as it did; another
    /// is kept, and a file without one reads the default.
    #[test]
    fn roughness_is_left_out_at_its_default() {
        let g = Grain {
            amount: 0.4,
            ..Grain::default()
        };
        let json = serde_json::to_value(g).unwrap();
        assert!(json.get("roughness").is_none(), "{json}");
        let back: Grain = serde_json::from_value(json).unwrap();
        assert_eq!(back, g);
        let rough = Grain {
            roughness: 0.8,
            ..g
        };
        let json = serde_json::to_value(rough).unwrap();
        assert!(
            (json["roughness"].as_f64().unwrap() - 0.8).abs() < 1e-6,
            "{json}"
        );
        assert_eq!(serde_json::from_value::<Grain>(json).unwrap(), rough);
    }

    /// Mean, root mean square and the largest magnitude of the green
    /// channel over a grid.
    fn stats(g: &Grain) -> (f32, f32, f32) {
        let steps = 300;
        let (mut sum, mut sq, mut max) = (0.0f64, 0.0f64, 0.0f32);
        for i in 0..steps {
            for j in 0..steps {
                let n = g.at(
                    i as f32 / steps as f32 * 0.02,
                    j as f32 / steps as f32 * 0.02,
                    1.5,
                )[1];
                sum += n as f64;
                sq += (n * n) as f64;
                max = max.max(n.abs());
            }
        }
        let n = (steps * steps) as f64;
        ((sum / n) as f32, (sq / n).sqrt() as f32, max)
    }

    #[test]
    fn the_grain_is_zero_mean_bounded_smooth_and_never_the_same_twice() {
        let g = Grain {
            enabled: true,
            amount: 1.0,
            size: 0.5,
            roughness: ROUGHNESS,
            kind: Kind::Cubic,
        };
        let (mean, rms, max) = stats(&g);
        assert!(mean.abs() < 0.05, "{mean}");
        assert!((0.25..0.6).contains(&rms), "{rms}");
        assert!(max < 2.5, "{max}");
        // Nearby points are alike: a step of a hundredth of a cell.
        let a = g.at(0.3, 0.2, 1.5);
        let b = g.at(0.3 + 0.000005, 0.2, 1.5);
        assert!((a[1] - b[1]).abs() < 0.08, "{a:?} {b:?}");
        // The same place is the same grain, and half the amount is half.
        assert_eq!(g.at(0.3, 0.2, 1.5), a);
        let half = Grain { amount: 0.5, ..g };
        assert!((half.at(0.3, 0.2, 1.5)[1] - a[1] / 2.0).abs() < 1e-6);
        // A cell along is not the same grain again, nor a hundred.
        let cell = 0.5 / 1000.0;
        // Sized up, the crystals stay where they are: the fields at
        // one size and a third more are alike, across an octave too.
        let alike = |a: &Grain, b: &Grain| {
            let (mut ab, mut aa, mut bb) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..120 {
                for j in 0..120 {
                    let (u, v) = (0.2 + i as f32 * 0.00004, 0.3 + j as f32 * 0.00004);
                    let (x, y) = (a.at(u, v, 1.5)[1] as f64, b.at(u, v, 1.5)[1] as f64);
                    ab += x * y;
                    aa += x * x;
                    bb += y * y;
                }
            }
            (ab / (aa * bb).sqrt()) as f32
        };
        let bigger = Grain { size: 0.65, ..g };
        assert!(alike(&g, &bigger) > 0.5, "{}", alike(&g, &bigger));
        let across = Grain { size: 0.85, ..g };
        assert!(alike(&g, &across) > 0.3, "{}", alike(&g, &across));
        assert_eq!(g.level(), (2, 1.25));
        assert_ne!(g.at(0.3 + cell, 0.2, 1.5), a);
        assert_ne!(g.at(0.3 + 100.0 * cell, 0.2, 1.5), a);
        // The dyes: the channels differ.
        let mut apart = 0;
        for i in 0..50 {
            let n = g.at(0.1 + i as f32 * 0.0003, 0.4, 1.5);
            if (n[0] - n[2]).abs() > 0.02 {
                apart += 1;
            }
        }
        assert!(apart > 10, "{apart}");
        assert!(Grain::default().is_off());
        // Tabular grain is the finer: over a quarter of a cell it
        // changes more, for its spread, than cubic does; and it too is
        // about the amount.
        let tabular = Grain {
            kind: Kind::Tabular,
            ..g
        };
        let (tmean, trms, _) = stats(&tabular);
        assert!(tmean.abs() < 0.05, "{tmean}");
        assert!((0.25..0.6).contains(&trms), "{trms}");
        let fineness = |g: &Grain, rms: f32| {
            let mut d = 0.0;
            for i in 0..400 {
                let u = 0.05 + i as f32 * 0.00013;
                d += (g.at(u, 0.3, 1.5)[1] - g.at(u + cell / 4.0, 0.3, 1.5)[1]).abs();
            }
            d / 400.0 / rms
        };
        assert!(fineness(&tabular, trms) > fineness(&g, rms) * 1.2);
        assert_eq!(Kind::from_name("Tabular"), Some(Kind::Tabular));
        // The weighting: the midtones take more than either end,
        // neither end under half the peak, and the ends (the curve's
        // minimum) are the weakest points there are.
        let peak = Grain::weight(GRAIN_PEAK);
        let dark = Grain::weight(0.05);
        let mid = Grain::weight(0.55);
        let light = Grain::weight(0.95);
        assert!(mid > dark, "{mid} {dark}");
        assert!(mid > light, "{mid} {light}");
        assert!(dark >= peak * 0.5 - 1e-4, "{dark} {peak}");
        assert!(light >= peak * 0.5 - 1e-4, "{light} {peak}");
        let (shadow_end, highlight_end) = (Grain::weight(0.0), Grain::weight(1.0));
        assert!(shadow_end >= peak * 0.5 - 1e-4, "{shadow_end} {peak}");
        assert!(highlight_end >= peak * 0.5 - 1e-4, "{highlight_end} {peak}");
        for l in 0..=20 {
            let w = Grain::weight(l as f32 / 20.0);
            assert!(w >= shadow_end.min(highlight_end) - 1e-4, "{l} {w}");
        }
        // Applied: nothing leaves 0..1.
        let one = [1.0; 3];
        assert_eq!(Grain::apply(one, [1.0; 3]), [1.0; 3]);
        assert_eq!(Grain::apply([-1.0; 3], [0.0; 3]), [0.0; 3]);
    }
}
