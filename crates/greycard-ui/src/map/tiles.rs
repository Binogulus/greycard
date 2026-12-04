//! Slippy Map tile fetcher, disk/memory cache, and CPU canvas compositor.
//!
//! Supports three tile styles matching RapidRAW:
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
                format!("https://tile.openstreetmap.org/{}/{}/{}.png", self.z, self.x, self.y)
            }
            MapStyle::Satellite => format!(
                "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{}/{}/{}",
                self.z, self.y, self.x
            ),
        }
    }
}

/// Decoded 256×256 RGBA tile stored in memory.
struct CachedTile {
    rgba: Vec<u8>,
    last_used: u64,
}

struct FetchQueue {
    pending: VecDeque<TileKey>,
    queued_or_inflight: HashSet<TileKey>,
    failed: HashSet<TileKey>,
    closed: bool,
}

/// Shared tile cache + background HTTP fetcher pool.
pub struct TileManager {
    cache_dir: Option<PathBuf>,
    tiles: Arc<Mutex<HashMap<TileKey, CachedTile>>>,
    queue: Arc<(Mutex<FetchQueue>, Condvar)>,
    version: Arc<AtomicU64>,
    tick: u64,
}

const MAX_MEMORY_TILES: usize = 320;
const WORKER_COUNT: usize = 4;

impl TileManager {
    /// Start the tile manager with a notification callback invoked on a worker
    /// thread whenever a tile becomes available (typically calls
    /// `slint::invoke_from_event_loop` to repaint the map).
    pub fn new(on_tile_ready: Arc<dyn Fn() + Send + Sync>) -> Self {
        let cache_dir = dirs::cache_dir().map(|d| d.join("greycard").join("map-tiles"));
        let tiles: Arc<Mutex<HashMap<TileKey, CachedTile>>> = Arc::new(Mutex::new(HashMap::new()));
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
            let tiles = Arc::clone(&tiles);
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
                        let rgba = load_or_fetch_tile(&agent, cache_dir.as_deref(), key);

                        if let Some(rgba) = rgba {
                            let mut map = tiles.lock().unwrap();
                            map.insert(
                                key,
                                CachedTile {
                                    rgba,
                                    last_used: u64::MAX,
                                },
                            );
                            drop(map);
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
            tiles,
            queue,
            version,
            tick: 0,
        }
    }

    /// Monotonically increasing counter incremented whenever a new tile is decoded.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn request_tile(&self, key: TileKey) {
        let (lock, cvar) = &*self.queue;
        let mut q = lock.lock().unwrap();
        if q.failed.contains(&key) {
            return;
        }
        if q.queued_or_inflight.insert(key) {
            // Prioritize the most recently requested tiles (front of queue).
            if q.pending.len() > 96
                && let Some(evicted) = q.pending.pop_back()
            {
                q.queued_or_inflight.remove(&evicted);
            }
            q.pending.push_front(key);
            cvar.notify_one();
        }
    }

    /// Composite the current map viewport into a Slint `Image`.
    pub fn render_viewport(
        &mut self,
        style: MapStyle,
        center_lat: f64,
        center_lon: f64,
        zoom: f64,
        width: u32,
        height: u32,
    ) -> Image {
        let w = width.max(1);
        let h = height.max(1);
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
        let pixels = buf.make_mut_bytes();

        // Background color matching RapidRAW (.leaflet-container)
        let bg: [u8; 4] = match style {
            MapStyle::Dark => [9, 13, 22, 255],
            MapStyle::Osm => [212, 218, 220, 255],
            MapStyle::Satellite => [11, 18, 30, 255],
        };
        for chunk in pixels.as_chunks_mut::<4>().0 {
            *chunk = bg;
        }

        let z_int = (zoom.round() as i32).clamp(0, 19) as u8;
        let scale = 2.0_f64.powf(zoom - f64::from(z_int));
        let tile_screen_size = TILE_SIZE * scale;

        let (center_wx, center_wy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
        let top_left_wx = center_wx - f64::from(w) * 0.5;
        let top_left_wy = center_wy - f64::from(h) * 0.5;

        let min_tx = (top_left_wx / tile_screen_size).floor() as i32;
        let max_tx = ((top_left_wx + f64::from(w)) / tile_screen_size).floor() as i32;
        let min_ty = (top_left_wy / tile_screen_size).floor() as i32;
        let max_ty = ((top_left_wy + f64::from(h)) / tile_screen_size).floor() as i32;

        let n_tiles = 1_i32 << z_int;
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;

        let mut to_request = Vec::new();
        {
            let mut map = self.tiles.lock().unwrap();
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

                    let dst_x0 = (f64::from(tx) * tile_screen_size - top_left_wx).floor() as i32;
                    let dst_y0 = (f64::from(ty) * tile_screen_size - top_left_wy).floor() as i32;
                    let dst_x1 =
                        (f64::from(tx + 1) * tile_screen_size - top_left_wx).ceil() as i32;
                    let dst_y1 =
                        (f64::from(ty + 1) * tile_screen_size - top_left_wy).ceil() as i32;

                    if let Some(entry) = map.get_mut(&key) {
                        entry.last_used = tick;
                        blit_tile_region(
                            &entry.rgba,
                            0.0,
                            0.0,
                            256.0,
                            256.0,
                            pixels,
                            w as i32,
                            h as i32,
                            dst_x0,
                            dst_y0,
                            dst_x1,
                            dst_y1,
                        );
                    } else {
                        to_request.push(key);
                        // Try a lower-zoom ancestor tile as a smooth placeholder while fetching.
                        let mut pz = z_int;
                        let mut px = wrapped_tx;
                        let mut py = ty;
                        let mut sub_x = 0.0_f64;
                        let mut sub_y = 0.0_f64;
                        let mut sub_span = 256.0_f64;
                        for _ in 0..4 {
                            if pz == 0 {
                                break;
                            }
                            let bx = px & 1;
                            let by = py & 1;
                            pz -= 1;
                            px >>= 1;
                            py >>= 1;
                            sub_span *= 0.5;
                            sub_x = sub_x * 0.5 + f64::from(bx) * 128.0;
                            sub_y = sub_y * 0.5 + f64::from(by) * 128.0;
                            let pkey = TileKey {
                                style,
                                z: pz,
                                x: px,
                                y: py,
                            };
                            if let Some(parent) = map.get_mut(&pkey) {
                                parent.last_used = tick;
                                blit_tile_region(
                                    &parent.rgba,
                                    sub_x,
                                    sub_y,
                                    sub_span,
                                    sub_span,
                                    pixels,
                                    w as i32,
                                    h as i32,
                                    dst_x0,
                                    dst_y0,
                                    dst_x1,
                                    dst_y1,
                                );
                                break;
                            }
                        }
                    }
                }
            }

            // Evict least-recently-used tiles if over memory budget.
            if map.len() > MAX_MEMORY_TILES {
                let mut entries: Vec<(TileKey, u64)> =
                    map.iter().map(|(k, v)| (*k, v.last_used)).collect();
                entries.sort_by_key(|(_, used)| *used);
                let remove_count = map.len() - MAX_MEMORY_TILES;
                for (k, _) in entries.into_iter().take(remove_count) {
                    map.remove(&k);
                }
            }
        }

        for key in to_request {
            self.request_tile(key);
        }

        let _ = &self.cache_dir;
        Image::from_rgba8(buf)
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

#[allow(clippy::too_many_arguments)]
fn blit_tile_region(
    src: &[u8],
    src_x0: f64,
    src_y0: f64,
    src_w: f64,
    src_h: f64,
    dst: &mut [u8],
    dst_w: i32,
    dst_h: i32,
    dx0: i32,
    dy0: i32,
    dx1: i32,
    dy1: i32,
) {
    let span_x = (dx1 - dx0).max(1);
    let span_y = (dy1 - dy0).max(1);

    let cx0 = dx0.max(0);
    let cy0 = dy0.max(0);
    let cx1 = dx1.min(dst_w);
    let cy1 = dy1.min(dst_h);
    if cx0 >= cx1 || cy0 >= cy1 {
        return;
    }

    // Fast path: 1:1 full tile blit (exact integer zoom, the common pan case).
    if span_x == 256
        && span_y == 256
        && src_x0 == 0.0
        && src_y0 == 0.0
        && src_w == 256.0
        && src_h == 256.0
    {
        let sx_start = (cx0 - dx0) as usize;
        let copy_bytes = ((cx1 - cx0) as usize) * 4;
        let dst_stride = (dst_w as usize) * 4;
        let dst_x_off = (cx0 as usize) * 4;
        let src_x_off = sx_start * 4;
        for y in cy0..cy1 {
            let sy = (y - dy0) as usize;
            let src_off = sy * 256 * 4 + src_x_off;
            let dst_off = (y as usize) * dst_stride + dst_x_off;
            dst[dst_off..dst_off + copy_bytes]
                .copy_from_slice(&src[src_off..src_off + copy_bytes]);
        }
        return;
    }

    // Fixed-point 16.16 scaled blit (no per-pixel float division).
    let step_x = ((src_w / f64::from(span_x)) * 65536.0) as u32;
    let step_y = ((src_h / f64::from(span_y)) * 65536.0) as u32;
    let start_sx = ((src_x0 + (f64::from(cx0 - dx0) + 0.5) * src_w / f64::from(span_x)) * 65536.0)
        .max(0.0) as u32;
    let mut sy_fp = ((src_y0 + (f64::from(cy0 - dy0) + 0.5) * src_h / f64::from(span_y)) * 65536.0)
        .max(0.0) as u32;

    let dst_stride = (dst_w as usize) * 4;
    for y in cy0..cy1 {
        let ty = ((sy_fp >> 16) as usize).min(255);
        sy_fp = sy_fp.wrapping_add(step_y);
        let dst_row = (y as usize) * dst_stride;
        let src_row = ty * 256 * 4;
        let mut sx_fp = start_sx;
        for x in cx0..cx1 {
            let tx = ((sx_fp >> 16) as usize).min(255);
            sx_fp = sx_fp.wrapping_add(step_x);
            let si = src_row + tx * 4;
            let di = dst_row + (x as usize) * 4;
            dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
}

fn load_or_fetch_tile(
    agent: &ureq::Agent,
    cache_dir: Option<&std::path::Path>,
    key: TileKey,
) -> Option<Vec<u8>> {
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

    Some(rgba)
}

/// Applies the exact CSS `invert(100%) hue-rotate(180deg) brightness(85%)` filter
/// used by RapidRAW's `.dark-map-tiles .leaflet-tile`.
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
