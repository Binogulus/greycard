//! Slippy Map tile fetcher, disk/memory cache, and GPU-cached tile list builder.
//!
//! Supports three tile styles:
//! - Dark OSM (standard OSM tiles with CSS-equivalent `invert(100%) hue-rotate(180deg) brightness(85%)`)
//! - Standard OSM (`https://tile.openstreetmap.org/{z}/{x}/{y}.png`)
//! - Satellite (`https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}`)

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use image::GenericImageView;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::{MapStyle, TILE_SIZE, lat_lon_to_world_px};

/// Unique key for a cached 256×256 map tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub style: MapStyle,
    pub z: u8,
    pub x: i32,
    pub y: i32,
}

impl TileKey {
    /// Underlying tile source key: `Dark` and `Osm` share the exact same raw PNG
    /// from OpenStreetMap, so we only download & cache the raw PNG once on disk.
    fn disk_subdir(self) -> &'static str {
        match self.style {
            MapStyle::Dark | MapStyle::Osm => "osm",
            MapStyle::Satellite => "satellite",
        }
    }

    fn url(self) -> String {
        match self.style {
            MapStyle::Dark | MapStyle::Osm => {
                format!(
                    "https://tile.openstreetmap.org/{}/{}/{}.png",
                    self.z, self.x, self.y
                )
            }
            MapStyle::Satellite => format!(
                "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{}/{}/{}",
                self.z, self.y, self.x
            ),
        }
    }
}

/// One tile positioned in screen coordinates for Slint's GPU-cached `Image` layer.
pub struct VisibleTile {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub img: Image,
}

/// Decoded 256×256 tile cached as a Slint `Image` on the UI thread.
/// Cloning `Image` is O(1) and preserves its `ImageCacheKey` so femtovg keeps
/// the texture resident in VRAM across pan/zoom frames with zero CPU re-encoding.
struct CachedImage {
    img: Image,
    last_used: u64,
}

struct FetchQueue {
    pending: VecDeque<TileKey>,
    queued_or_inflight: HashSet<TileKey>,
    failed: HashSet<TileKey>,
    closed: bool,
}

type IncomingTiles = Arc<Mutex<Vec<(TileKey, SharedPixelBuffer<Rgba8Pixel>)>>>;

/// Shared tile cache + background HTTP fetcher pool.
pub struct TileManager {
    cache_dir: Option<PathBuf>,
    images: HashMap<TileKey, CachedImage>,
    incoming: IncomingTiles,
    queue: Arc<(Mutex<FetchQueue>, Condvar)>,
    version: Arc<AtomicU64>,
    tick: u64,
    last_view_key: Option<(MapStyle, u8)>,
}

const MAX_MEMORY_TILES: usize = 320;
const WORKER_COUNT: usize = 4;

impl TileManager {
    /// Start the tile manager with a notification callback invoked on a worker
    /// thread whenever a tile becomes available (typically schedules a coalesced
    /// repaint on the Slint event loop).
    pub fn new(on_tile_ready: Arc<dyn Fn() + Send + Sync>) -> Self {
        let cache_dir = dirs::cache_dir().map(|d| d.join("greycard").join("map-tiles"));
        let incoming: IncomingTiles = Arc::new(Mutex::new(Vec::new()));
        let version = Arc::new(AtomicU64::new(0));
        let queue = Arc::new((
            Mutex::new(FetchQueue {
                pending: VecDeque::new(),
                queued_or_inflight: HashSet::new(),
                failed: HashSet::new(),
                closed: false,
            }),
            Condvar::new(),
        ));

        for idx in 0..WORKER_COUNT {
            let incoming = Arc::clone(&incoming);
            let queue = Arc::clone(&queue);
            let version = Arc::clone(&version);
            let cache_dir = cache_dir.clone();
            let notify = Arc::clone(&on_tile_ready);
            let _ = std::thread::Builder::new()
                .name(format!("greycard-map-tile-{idx}"))
                .spawn(move || {
                    let agent = ureq::Agent::config_builder()
                        .timeout_global(Some(Duration::from_secs(10)))
                        .user_agent(format!(
                            "greycard/{} (+https://github.com/jessolmstead/greycard)",
                            env!("CARGO_PKG_VERSION")
                        ))
                        .build()
                        .new_agent();

                    loop {
                        let key = {
                            let (lock, cvar) = &*queue;
                            let mut q = lock.lock().unwrap();
                            while q.pending.is_empty() && !q.closed {
                                q = cvar.wait(q).unwrap();
                            }
                            if q.closed {
                                break;
                            }
                            q.pending.pop_front()
                        };

                        let Some(key) = key else { continue };
                        let buf = load_or_fetch_tile(&agent, cache_dir.as_deref(), key);

                        if let Some(buf) = buf {
                            incoming.lock().unwrap().push((key, buf));
                            version.fetch_add(1, Ordering::Release);
                            notify();
                        } else {
                            let (lock, _) = &*queue;
                            let mut q = lock.lock().unwrap();
                            q.failed.insert(key);
                        }

                        let (lock, _) = &*queue;
                        let mut q = lock.lock().unwrap();
                        q.queued_or_inflight.remove(&key);
                    }
                });
        }

        Self {
            cache_dir,
            images: HashMap::new(),
            incoming,
            queue,
            version,
            tick: 0,
            last_view_key: None,
        }
    }

    /// Monotonically increasing counter incremented whenever a new tile is decoded.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn drain_incoming(&mut self) {
        let ready: Vec<_> = {
            let mut inc = self.incoming.lock().unwrap();
            if inc.is_empty() {
                return;
            }
            std::mem::take(&mut *inc)
        };
        let tick = self.tick;
        for (key, buf) in ready {
            self.images.insert(
                key,
                CachedImage {
                    img: Image::from_rgba8(buf),
                    last_used: tick,
                },
            );
        }
    }

    fn drop_stale_pending(&self, style: MapStyle, z: u8) {
        let (lock, _) = &*self.queue;
        let mut q = lock.lock().unwrap();
        let mut kept = VecDeque::with_capacity(q.pending.len());
        while let Some(k) = q.pending.pop_front() {
            if k.style == style && k.z == z {
                kept.push_back(k);
            } else {
                q.queued_or_inflight.remove(&k);
            }
        }
        q.pending = kept;
    }

    fn request_tiles(&self, keys: &[TileKey]) {
        if keys.is_empty() {
            return;
        }
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap();
        let mut added = 0usize;
        for &key in keys {
            if q.failed.contains(&key) {
                continue;
            }
            if q.queued_or_inflight.insert(key) {
                // Prioritize the most recently requested tiles (front of queue).
                if q.pending.len() > 96
                    && let Some(evicted) = q.pending.pop_back()
                {
                    q.queued_or_inflight.remove(&evicted);
                }
                q.pending.push_front(key);
                added += 1;
            }
        }
        if added > 1 {
            cvar.notify_all();
        } else if added == 1 {
            cvar.notify_one();
        }
    }

    /// Build the list of GPU-cached Slint `Image` tiles covering the current viewport.
    ///
    /// Ancestor placeholder tiles (for tiles still fetching) are placed first so
    /// full-resolution tiles render cleanly on top of them.
    pub fn visible_tiles(
        &mut self,
        style: MapStyle,
        center_lat: f64,
        center_lon: f64,
        zoom: f64,
        width: f64,
        height: f64,
    ) -> Vec<VisibleTile> {
        let w = width.max(1.0);
        let h = height.max(1.0);

        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        self.drain_incoming();

        let z_int = (zoom.round() as i32).clamp(0, 19) as u8;
        let view_key = (style, z_int);
        if self.last_view_key != Some(view_key) {
            self.last_view_key = Some(view_key);
            self.drop_stale_pending(style, z_int);
        }

        let scale = 2.0_f64.powf(zoom - f64::from(z_int));
        let tile_screen_size = TILE_SIZE * scale;

        let (center_wx, center_wy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
        let top_left_wx = center_wx - w * 0.5;
        let top_left_wy = center_wy - h * 0.5;

        let min_tx = (top_left_wx / tile_screen_size).floor() as i32;
        let max_tx = ((top_left_wx + w) / tile_screen_size).floor() as i32;
        let min_ty = (top_left_wy / tile_screen_size).floor() as i32;
        let max_ty = ((top_left_wy + h) / tile_screen_size).floor() as i32;

        let n_tiles = 1_i32 << z_int;
        let mut ancestors: Vec<VisibleTile> = Vec::new();
        let mut seen_ancestors: HashSet<(u8, i32, i32)> = HashSet::new();
        let mut foreground: Vec<VisibleTile> = Vec::new();
        let mut to_request: Vec<TileKey> = Vec::new();

        for ty in min_ty..=max_ty {
            if ty < 0 || ty >= n_tiles {
                continue;
            }
            for tx in min_tx..=max_tx {
                let wrapped_tx = tx.rem_euclid(n_tiles);
                let key = TileKey {
                    style,
                    z: z_int,
                    x: wrapped_tx,
                    y: ty,
                };

                if let Some(entry) = self.images.get_mut(&key) {
                    entry.last_used = tick;
                    let x = (f64::from(tx) * tile_screen_size - top_left_wx).floor() as f32;
                    let y = (f64::from(ty) * tile_screen_size - top_left_wy).floor() as f32;
                    // +1px overlap avoids subpixel hairline seams at fractional scales.
                    let size = tile_screen_size.ceil() as f32;
                    foreground.push(VisibleTile {
                        x,
                        y,
                        size,
                        img: entry.img.clone(),
                    });
                } else {
                    to_request.push(key);
                    // Draw a lower-zoom ancestor tile underneath while this tile loads.
                    let mut pz = z_int;
                    let mut ptx = tx;
                    let mut pty = ty;
                    for shift in 1..=4_u32 {
                        if pz == 0 {
                            break;
                        }
                        pz -= 1;
                        ptx = ptx.div_euclid(2);
                        pty = pty.div_euclid(2);
                        let p_n = 1_i32 << pz;
                        let wrapped_px = ptx.rem_euclid(p_n);
                        let pkey = TileKey {
                            style,
                            z: pz,
                            x: wrapped_px,
                            y: pty,
                        };
                        if let Some(parent) = self.images.get_mut(&pkey) {
                            parent.last_used = tick;
                            if seen_ancestors.insert((pz, ptx, pty)) {
                                let p_size = tile_screen_size * f64::from(1_u32 << shift);
                                let px = (f64::from(ptx) * p_size - top_left_wx).floor() as f32;
                                let py = (f64::from(pty) * p_size - top_left_wy).floor() as f32;
                                ancestors.push(VisibleTile {
                                    x: px,
                                    y: py,
                                    size: p_size.ceil() as f32,
                                    img: parent.img.clone(),
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }

        // Evict least-recently-used tiles if over memory budget.
        if self.images.len() > MAX_MEMORY_TILES {
            let mut entries: Vec<(TileKey, u64)> =
                self.images.iter().map(|(k, v)| (*k, v.last_used)).collect();
            entries.sort_by_key(|(_, used)| *used);
            let remove_count = self.images.len() - MAX_MEMORY_TILES;
            for (k, _) in entries.into_iter().take(remove_count) {
                self.images.remove(&k);
            }
        }

        self.request_tiles(&to_request);

        let _ = &self.cache_dir;
        ancestors.extend(foreground);
        ancestors
    }
}

impl Drop for TileManager {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap();
        q.closed = true;
        cvar.notify_all();
    }
}

fn load_or_fetch_tile(
    agent: &ureq::Agent,
    cache_dir: Option<&std::path::Path>,
    key: TileKey,
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let disk_path = cache_dir.map(|dir| {
        dir.join(key.disk_subdir())
            .join(key.z.to_string())
            .join(key.x.to_string())
            .join(format!("{}.tile", key.y))
    });

    let raw_bytes = if let Some(ref path) = disk_path
        && let Ok(bytes) = std::fs::read(path)
        && !bytes.is_empty()
    {
        bytes
    } else {
        let url = key.url();
        let mut resp = agent.get(&url).call().ok()?;
        let bytes = resp.body_mut().read_to_vec().ok()?;
        if bytes.is_empty() {
            return None;
        }
        if let Some(ref path) = disk_path {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, &bytes);
        }
        bytes
    };

    let img = image::load_from_memory(&raw_bytes).ok()?;
    let rgba_img = if img.dimensions() == (256, 256) {
        img.to_rgba8()
    } else {
        img.resize_exact(256, 256, image::imageops::FilterType::Triangle)
            .to_rgba8()
    };
    let mut rgba = rgba_img.into_raw();

    if key.style == MapStyle::Dark {
        apply_dark_osm_filter(&mut rgba);
    }

    Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &rgba, 256, 256,
    ))
}

/// Applies the CSS `invert(100%) hue-rotate(180deg) brightness(85%)` filter
/// for the dark map style.
fn apply_dark_osm_filter(rgba: &mut [u8]) {
    // W3C Filter Effects 1.0 hue-rotate(180deg) matrix (cos=-1, sin=0):
    // [ -0.574,  1.430,  0.144 ]
    // [  0.426,  0.430,  0.144 ]
    // [  0.426,  1.430, -0.856 ]
    const BRIGHT: f32 = 0.85;
    for px in rgba.as_chunks_mut::<4>().0 {
        let r = (255 - px[0]) as f32;
        let g = (255 - px[1]) as f32;
        let b = (255 - px[2]) as f32;

        let nr = (-0.574 * r + 1.430 * g + 0.144 * b) * BRIGHT;
        let ng = (0.426 * r + 0.430 * g + 0.144 * b) * BRIGHT;
        let nb = (0.426 * r + 1.430 * g - 0.856 * b) * BRIGHT;

        px[0] = nr.clamp(0.0, 255.0) as u8;
        px[1] = ng.clamp(0.0, 255.0) as u8;
        px[2] = nb.clamp(0.0, 255.0) as u8;
    }
}
