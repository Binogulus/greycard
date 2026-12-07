//! Native interactive Map View & Geotagging engine.
//!
//! Provides Web Mercator math, Slippy Map tile rendering (`tiles`),
//! screen-space photo clustering (30 px radius, disabled at zoom >= 16),
//! non-destructive GPS undo history, and background EXIF GPS probing with a
//! persistent disk cache.

pub mod tiles;

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use greycard_core::gps::GpsCoord;
use greycard_edit::meta::GpsEdit;
use serde::{Deserialize, Serialize};

pub const TILE_SIZE: f64 = 256.0;
pub const MIN_ZOOM: f64 = 2.0;
pub const MAX_ZOOM: f64 = 19.0;
pub const MAX_CLUSTER_RADIUS: f64 = 30.0;
pub const COINCIDENT_CLUSTER_RADIUS: f64 = 10.0;
pub const DISABLE_CLUSTERING_AT_ZOOM: f64 = 16.0;

/// Available map tile styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapStyle {
    #[default]
    Dark,
    Osm,
    Satellite,
}

impl MapStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            MapStyle::Dark => "dark",
            MapStyle::Osm => "osm",
            MapStyle::Satellite => "satellite",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "osm" => MapStyle::Osm,
            "satellite" => MapStyle::Satellite,
            _ => MapStyle::Dark,
        }
    }

    pub fn attribution(self) -> &'static str {
        match self {
            MapStyle::Dark | MapStyle::Osm => "© OpenStreetMap contributors",
            MapStyle::Satellite => "Tiles © Esri — World Imagery",
        }
    }
}

/// Normalize longitude to `[-180.0, 180.0)`.
pub fn normalize_lon(lon: f64) -> f64 {
    ((((lon + 180.0) % 360.0) + 360.0) % 360.0) - 180.0
}

/// Clamp latitude to valid Web Mercator range.
pub fn clamp_lat(lat: f64) -> f64 {
    lat.clamp(-85.05112878, 85.05112878)
}

/// Convert WGS84 `(lat, lon)` to Web Mercator world pixel coordinates at `zoom`.
pub fn lat_lon_to_world_px(lat: f64, lon: f64, zoom: f64) -> (f64, f64) {
    let scale = TILE_SIZE * 2.0_f64.powf(zoom);
    let x = (lon + 180.0) / 360.0 * scale;
    let lat_rad = clamp_lat(lat).to_radians();
    let y = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / PI) * 0.5 * scale;
    (x, y)
}

/// Convert Web Mercator world pixel coordinates at `zoom` back to WGS84 `(lat, lon)`.
pub fn world_px_to_lat_lon(wx: f64, wy: f64, zoom: f64) -> (f64, f64) {
    let scale = TILE_SIZE * 2.0_f64.powf(zoom);
    let lon = normalize_lon(wx / scale * 360.0 - 180.0);
    let n = PI - 2.0 * PI * (wy / scale);
    let lat = clamp_lat(n.sinh().atan().to_degrees());
    (lat, lon)
}

/// Project `(lat, lon)` into viewport pixel coordinates relative to top-left `(0, 0)`.
pub fn lat_lon_to_screen(
    lat: f64,
    lon: f64,
    center_lat: f64,
    center_lon: f64,
    zoom: f64,
    viewport_w: f64,
    viewport_h: f64,
) -> (f64, f64) {
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let (px, py) = lat_lon_to_world_px(lat, lon, zoom);
    let world_w = TILE_SIZE * 2.0_f64.powf(zoom);
    let mut dx = px - cx;
    if dx > world_w * 0.5 {
        dx -= world_w;
    } else if dx < -world_w * 0.5 {
        dx += world_w;
    }
    (viewport_w * 0.5 + dx, viewport_h * 0.5 + (py - cy))
}

/// Convert a viewport pixel `(sx, sy)` to WGS84 `(lat, lon)`.
pub fn screen_to_lat_lon(
    sx: f64,
    sy: f64,
    center_lat: f64,
    center_lon: f64,
    zoom: f64,
    viewport_w: f64,
    viewport_h: f64,
) -> (f64, f64) {
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let wx = cx + (sx - viewport_w * 0.5);
    let wy = cy + (sy - viewport_h * 0.5);
    world_px_to_lat_lon(wx, wy, zoom)
}

/// Compute `(center_lat, center_lon, zoom)` that fits all `coords` inside
/// `(viewport_w, viewport_h)` with `padding` pixels on each side, capped at `max_zoom`.
pub fn fit_bounds(
    coords: &[(f64, f64)],
    viewport_w: f64,
    viewport_h: f64,
    padding: f64,
    max_zoom: f64,
) -> (f64, f64, f64) {
    if coords.is_empty() {
        return (20.0, 0.0, 2.0);
    }
    if coords.len() == 1 {
        return (coords[0].0, coords[0].1, max_zoom.min(16.0));
    }

    let mut min_lat = f64::INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    let mut min_lon = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;
    for &(lat, lon) in coords {
        min_lat = min_lat.min(lat);
        max_lat = max_lat.max(lat);
        min_lon = min_lon.min(lon);
        max_lon = max_lon.max(lon);
    }

    let center_lat = (min_lat + max_lat) * 0.5;
    let center_lon = (min_lon + max_lon) * 0.5;

    let avail_w = (viewport_w - padding * 2.0).max(64.0);
    let avail_h = (viewport_h - padding * 2.0).max(64.0);

    // Measure span at zoom 0 and solve for zoom.
    let (x0, y0) = lat_lon_to_world_px(max_lat, min_lon, 0.0);
    let (x1, y1) = lat_lon_to_world_px(min_lat, max_lon, 0.0);
    let dx = (x1 - x0).abs();
    let dy = (y1 - y0).abs();

    let zoom_x = if dx > 1e-9 {
        (avail_w / dx).log2()
    } else {
        max_zoom
    };
    let zoom_y = if dy > 1e-9 {
        (avail_h / dy).log2()
    } else {
        max_zoom
    };

    let zoom = zoom_x.min(zoom_y).clamp(MIN_ZOOM, max_zoom);
    (center_lat, center_lon, zoom)
}

/// Input point for clustering.
#[derive(Debug, Clone)]
pub struct GeotaggedItem {
    pub row_idx: usize,
    pub path: PathBuf,
    pub filename: String,
    pub lat: f64,
    pub lon: f64,
    pub is_raw: bool,
    pub has_native_gps: bool,
    pub is_gps_modified: bool,
}

/// Output pin or cluster on the map canvas.
#[derive(Debug, Clone)]
pub struct MapCluster {
    pub id: i32,
    pub screen_x: f32,
    pub screen_y: f32,
    /// Indices into the `geotagged` slice.
    pub members: Vec<usize>,
    /// Currently displayed member index within `members`.
    pub active_idx: usize,
}

/// Cluster geotagged items in screen space (`MAX_CLUSTER_RADIUS` px),
/// disabling clustering at `zoom >= DISABLE_CLUSTERING_AT_ZOOM`.
#[allow(clippy::too_many_arguments)]
pub fn cluster_markers(
    items: &[GeotaggedItem],
    center_lat: f64,
    center_lon: f64,
    zoom: f64,
    viewport_w: f64,
    viewport_h: f64,
    selected_paths: &HashSet<PathBuf>,
    active_path: Option<&Path>,
    preferred_front: Option<&Path>,
    remembered_active: &HashMap<PathBuf, usize>,
) -> Vec<MapCluster> {
    let margin = 160.0;
    let radius = if zoom >= DISABLE_CLUSTERING_AT_ZOOM {
        COINCIDENT_CLUSTER_RADIUS
    } else {
        MAX_CLUSTER_RADIUS
    };
    let radius_sq = radius * radius;

    // Project visible (plus margin) items.
    let mut projected: Vec<(usize, f64, f64)> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let (sx, sy) = lat_lon_to_screen(
            item.lat,
            item.lon,
            center_lat,
            center_lon,
            zoom,
            viewport_w,
            viewport_h,
        );
        if sx >= -margin
            && sx <= viewport_w + margin
            && sy >= -margin
            && sy <= viewport_h + margin
        {
            projected.push((i, sx, sy));
        }
    }

    let cell_size = radius.max(1.0);
    let cell_of = |x: f64, y: f64| -> (i32, i32) {
        ((x / cell_size).floor() as i32, (y / cell_size).floor() as i32)
    };
    let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    let mut clusters: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for (idx, sx, sy) in projected {
        let (gx, gy) = cell_of(sx, sy);
        let mut target: Option<usize> = None;
        'search: for ny in (gy - 1)..=(gy + 1) {
            for nx in (gx - 1)..=(gx + 1) {
                if let Some(bucket) = grid.get(&(nx, ny)) {
                    for &ci in bucket {
                        let c = &clusters[ci];
                        let dx = sx - c.0;
                        let dy = sy - c.1;
                        if dx * dx + dy * dy <= radius_sq {
                            target = Some(ci);
                            break 'search;
                        }
                    }
                }
            }
        }
        if let Some(ci) = target {
            let old_cell = cell_of(clusters[ci].0, clusters[ci].1);
            let n = clusters[ci].2.len() as f64;
            clusters[ci].0 = (clusters[ci].0 * n + sx) / (n + 1.0);
            clusters[ci].1 = (clusters[ci].1 * n + sy) / (n + 1.0);
            clusters[ci].2.push(idx);
            let new_cell = cell_of(clusters[ci].0, clusters[ci].1);
            if new_cell != old_cell {
                if let Some(bucket) = grid.get_mut(&old_cell)
                    && let Some(pos) = bucket.iter().position(|&id| id == ci)
                {
                    bucket.swap_remove(pos);
                }
                grid.entry(new_cell).or_default().push(ci);
            }
        } else {
            let ci = clusters.len();
            clusters.push((sx, sy, vec![idx]));
            grid.entry((gx, gy)).or_default().push(ci);
        }
    }

    clusters
        .into_iter()
        .enumerate()
        .map(|(cid, (sx, sy, members))| {
            // Pick active photo index: prefer most recently placed/repositioned photo,
            // then remembered wheel/stack index, then active_path, then any selected path, else 0.
            let first_key = &items[members[0]].path;
            let mut active_idx = preferred_front
                .and_then(|pf| members.iter().position(|&m| items[m].path == pf))
                .unwrap_or(usize::MAX);

            if active_idx == usize::MAX {
                active_idx = remembered_active
                    .get(first_key)
                    .copied()
                    .filter(|&i| i < members.len())
                    .unwrap_or(usize::MAX);
            }

            if active_idx == usize::MAX {
                if let Some(ap) = active_path
                    && let Some(pos) = members.iter().position(|&m| items[m].path == ap)
                {
                    active_idx = pos;
                } else if let Some(pos) = members
                    .iter()
                    .position(|&m| selected_paths.contains(&items[m].path))
                {
                    active_idx = pos;
                } else {
                    active_idx = 0;
                }
            }

            MapCluster {
                id: cid as i32,
                screen_x: sx as f32,
                screen_y: sy as f32,
                members,
                active_idx,
            }
        })
        .collect()
}

/// One photo's previous sidecar GPS state for `Ctrl+Z` undo.
#[derive(Debug, Clone)]
pub struct GpsUndoItem {
    pub path: PathBuf,
    pub previous_edit: GpsEdit,
}

/// One undoable GPS operation (may affect multiple photos at once).
#[derive(Debug, Clone)]
pub struct GpsUndoAction {
    pub items: Vec<GpsUndoItem>,
}

/// Cached native EXIF GPS entry on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedGpsEntry {
    size: u64,
    mtime: u64,
    lat: Option<f64>,
    lon: Option<f64>,
}

/// Persistent + in-memory cache of native EXIF GPS coordinates and unloaded
/// `.gcd` sidecar GPS overrides probed from disk.
pub struct NativeGpsCache {
    cache_path: Option<PathBuf>,
    entries: Arc<Mutex<HashMap<PathBuf, CachedGpsEntry>>>,
    probing: Arc<Mutex<HashSet<PathBuf>>>,
    sidecar_gps: Arc<Mutex<HashMap<PathBuf, GpsEdit>>>,
}

impl NativeGpsCache {
    pub fn load() -> Self {
        let cache_path = dirs::cache_dir().map(|d| d.join("greycard").join("map-gps-cache.json"));
        let mut map = HashMap::new();
        if let Some(ref path) = cache_path
            && let Ok(text) = std::fs::read_to_string(path)
            && let Ok(parsed) = serde_json::from_str::<HashMap<String, CachedGpsEntry>>(&text)
        {
            for (k, v) in parsed {
                map.insert(PathBuf::from(k), v);
            }
        }
        Self {
            cache_path,
            entries: Arc::new(Mutex::new(map)),
            probing: Arc::new(Mutex::new(HashSet::new())),
            sidecar_gps: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn stat_key(path: &Path) -> Option<(u64, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Some((meta.len(), mtime))
    }

    /// Look up cached native GPS for `path`.
    /// Returns `Some(Some(coord))` if cached with GPS, `Some(None)` if cached without GPS,
    /// or `None` if not yet probed.
    pub fn get(&self, path: &Path) -> Option<Option<GpsCoord>> {
        let entries = self.entries.lock().unwrap();
        let entry = entries.get(path)?;
        let coord = match (entry.lat, entry.lon) {
            (Some(lat), Some(lon)) => GpsCoord::from_degrees(lat, lon),
            _ => None,
        };
        Some(coord)
    }

    /// Look up the `.gcd` sidecar GPS override read from disk for an unloaded row.
    pub fn get_sidecar_gps(&self, path: &Path) -> Option<GpsEdit> {
        let map = self.sidecar_gps.lock().unwrap();
        map.get(path).copied()
    }

    /// Update the cached `.gcd` sidecar GPS override in memory.
    pub fn set_sidecar_gps(&self, path: PathBuf, edit: GpsEdit) {
        let mut map = self.sidecar_gps.lock().unwrap();
        map.insert(path, edit);
    }

    /// Read `.gcd` sidecars in parallel on a background thread for library rows
    /// whose sidecars haven't been lazily loaded into `State::sidecars` yet.
    /// Calls `on_done` if any sidecar carried a non-empty GPS override.
    pub fn probe_sidecar_gps(
        &self,
        paths: Vec<PathBuf>,
        on_done: Arc<dyn Fn() + Send + Sync>,
    ) {
        if paths.is_empty() {
            return;
        }
        let sidecar_gps = Arc::clone(&self.sidecar_gps);
        let _ = std::thread::Builder::new()
            .name("greycard-map-gcd-probe".into())
            .spawn(move || {
                use rayon::prelude::*;

                let found: Vec<(PathBuf, GpsEdit)> = paths
                    .par_iter()
                    .filter_map(|path| {
                        let sc = greycard_edit::Sidecar::load_as_file(path).ok().flatten()?;
                        if sc.meta.gps != GpsEdit::None {
                            Some((path.clone(), sc.meta.gps))
                        } else {
                            None
                        }
                    })
                    .collect();

                if !found.is_empty() {
                    let mut map = sidecar_gps.lock().unwrap();
                    for (path, edit) in found {
                        map.insert(path, edit);
                    }
                    drop(map);
                    on_done();
                }
            });
    }

    /// Spawn a background `rayon` probe for any paths not yet cached.
    /// All filesystem `stat()` checks happen on the background thread so the
    /// UI thread never stalls on large folders or network/external drives.
    pub fn probe_missing(&self, paths: Vec<PathBuf>, on_batch_done: Arc<dyn Fn() + Send + Sync>) {
        if paths.is_empty() {
            return;
        }

        let entries = Arc::clone(&self.entries);
        let probing = Arc::clone(&self.probing);
        let cache_path = self.cache_path.clone();

        let _ = std::thread::Builder::new()
            .name("greycard-map-gps-probe".into())
            .spawn(move || {
                use rayon::prelude::*;

                // Snapshot cached (size, mtime) under a brief lock, then run all
                // filesystem stat() checks outside the lock (in parallel) so the UI
                // thread's `get()` calls never block on slow or network drives.
                let cached_meta: HashMap<PathBuf, (u64, u64)> = {
                    let entries_map = entries.lock().unwrap();
                    paths
                        .iter()
                        .filter_map(|p| {
                            entries_map
                                .get(p)
                                .map(|c| (p.clone(), (c.size, c.mtime)))
                        })
                        .collect()
                };

                let stale_or_missing: Vec<PathBuf> = paths
                    .into_par_iter()
                    .filter(|p| {
                        if let Some(&(csz, cmt)) = cached_meta.get(p) {
                            match Self::stat_key(p) {
                                Some((sz, mt)) if csz == sz && cmt == mt => return false,
                                None => return false,
                                _ => {}
                            }
                        }
                        true
                    })
                    .collect();

                let to_probe: Vec<PathBuf> = {
                    let mut probing_set = probing.lock().unwrap();
                    stale_or_missing
                        .into_iter()
                        .filter(|p| probing_set.insert(p.clone()))
                        .collect()
                };

                if to_probe.is_empty() {
                    return;
                }

                for chunk in to_probe.chunks(64) {
                    let results: Vec<(PathBuf, CachedGpsEntry)> = chunk
                        .par_iter()
                        .map(|path| {
                            let (size, mtime) = Self::stat_key(path).unwrap_or((0, 0));
                            let probe = if greycard_core::decode::is_raw_path(path) {
                                greycard_core::decode::probe_ends_path(path)
                            } else {
                                greycard_core::picture::probe_path(path)
                            };
                            let gps = probe.ok().and_then(|p| p.gps);
                            let entry = CachedGpsEntry {
                                size,
                                mtime,
                                lat: gps.map(GpsCoord::lat),
                                lon: gps.map(GpsCoord::lon),
                            };
                            (path.clone(), entry)
                        })
                        .collect();

                    {
                        let mut map = entries.lock().unwrap();
                        let mut pset = probing.lock().unwrap();
                        for (path, entry) in results {
                            pset.remove(&path);
                            map.insert(path, entry);
                        }
                    }

                    on_batch_done();
                }

                // Persist updated cache to disk.
                if let Some(ref cpath) = cache_path {
                    let snapshot: HashMap<String, CachedGpsEntry> = {
                        let map = entries.lock().unwrap();
                        map.iter()
                            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.clone()))
                            .collect()
                    };
                    if let Some(parent) = cpath.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Ok(json) = serde_json::to_string(&snapshot) {
                        let _ = std::fs::write(cpath, json);
                    }
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator_roundtrip() {
        let (lat, lon) = (45.464211, 9.191383);
        let (wx, wy) = lat_lon_to_world_px(lat, lon, 12.0);
        let (rlat, rlon) = world_px_to_lat_lon(wx, wy, 12.0);
        assert!((rlat - lat).abs() < 1e-6);
        assert!((rlon - lon).abs() < 1e-6);
    }

    #[test]
    fn fit_bounds_centers_points() {
        let pts = vec![(45.0, 9.0), (46.0, 10.0)];
        let (clat, clon, zoom) = fit_bounds(&pts, 1000.0, 800.0, 50.0, 16.0);
        assert!((clat - 45.5).abs() < 1e-6);
        assert!((clon - 9.5).abs() < 1e-6);
        assert!(zoom >= 6.0 && zoom <= 12.0);
    }

    #[test]
    fn clustering_merges_nearby_and_splits_at_max_zoom() {
        let items = vec![
            GeotaggedItem {
                row_idx: 0,
                path: PathBuf::from("a.arw"),
                filename: "a.arw".into(),
                lat: 45.4642,
                lon: 9.1914,
                is_raw: true,
                has_native_gps: true,
                is_gps_modified: false,
            },
            GeotaggedItem {
                row_idx: 1,
                path: PathBuf::from("b.arw"),
                filename: "b.arw".into(),
                lat: 45.4643,
                lon: 9.1915,
                is_raw: true,
                has_native_gps: true,
                is_gps_modified: false,
            },
        ];
        let empty_sel = HashSet::new();
        let empty_rem = HashMap::new();

        let merged = cluster_markers(
            &items,
            45.46425,
            9.19145,
            10.0,
            1000.0,
            800.0,
            &empty_sel,
            None,
            Some(Path::new("b.arw")),
            &empty_rem,
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].members.len(), 2);
        assert_eq!(merged[0].active_idx, 1);

        let split = cluster_markers(
            &items,
            45.46425,
            9.19145,
            17.0,
            1000.0,
            800.0,
            &empty_sel,
            None,
            None,
            &empty_rem,
        );
        assert_eq!(split.len(), 2);

        // Coincident photos at the exact same location must stay clustered (keeping badge) even at zoom 19.
        let mut coincident = items.clone();
        coincident[1].lat = coincident[0].lat;
        coincident[1].lon = coincident[0].lon;
        let stacked_at_max_zoom = cluster_markers(
            &coincident,
            45.4642,
            9.1914,
            19.0,
            1000.0,
            800.0,
            &empty_sel,
            None,
            None,
            &empty_rem,
        );
        assert_eq!(stacked_at_max_zoom.len(), 1);
        assert_eq!(stacked_at_max_zoom[0].members.len(), 2);
    }
}
