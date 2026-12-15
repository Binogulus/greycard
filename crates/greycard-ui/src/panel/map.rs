//! Interactive Map View & Geotagging controller (`MapSheet` <-> `State`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use greycard_core::gps::GpsCoord;
use greycard_edit::meta::GpsEdit;
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, Timer,
    VecModel, Weak,
};

use crate::map::tiles::TileManager;
use crate::map::{
    GeotaggedItem, GpsUndoAction, GpsUndoItem, MAX_ZOOM, MIN_ZOOM, MapCluster, MapStyle,
    NativeGpsCache, clamp_lat, cluster_markers, fit_bounds, lat_lon_to_world_px, normalize_lon,
    screen_to_lat_lon, world_px_to_lat_lon,
};
use crate::{
    App, MapPinItem, MapTileItem, STATE, Shared, State, UnlocatedPhotoItem, Worker, settings,
    sidecars, tr,
};

struct MapRuntime {
    tiles: TileManager,
    gps_cache: NativeGpsCache,
    style: MapStyle,
    show_thumbnails: bool,
    dock_open: bool,
    dock_width: f32,
    center_lat: f64,
    center_lon: f64,
    zoom: f64,
    /// Last user zoom level persisted across sessions (`Settings::map_zoom`).
    saved_zoom: Option<f64>,
    /// Target photo to center the map on when opening Map View (from Library or Map selection).
    pending_focus_path: Option<PathBuf>,
    viewport_w: f64,
    viewport_h: f64,
    has_initial_fit: bool,
    last_folder_key: Option<PathBuf>,

    // Current view data
    geotagged: Vec<GeotaggedItem>,
    clusters: Vec<MapCluster>,
    unlocated_rows: Vec<usize>,
    unlocated_model: Rc<VecModel<UnlocatedPhotoItem>>,
    pins_model: Rc<VecModel<MapPinItem>>,
    tiles_model: Rc<VecModel<MapTileItem>>,
    /// Cached Slint `Image` per cell index (keyed by raw RGB slice pointer & len)
    /// so panning/zooming never re-clones or re-uploads thumbnails.
    thumb_images: HashMap<usize, (usize, usize, Image)>,
    /// Cached EXIF exposure summary per file index so refreshes never re-query SQLite.
    exif_cache: HashMap<usize, String>,
    /// Last rendered map viewport key `(style, lat, lon, zoom, w, h, tile_ver)`.
    last_map_key: Option<(MapStyle, u64, u64, u64, u32, u32, u64)>,
    /// Coalesces rapid view/filter change notifications into a single debounced refresh.
    view_refresh_pending: bool,
    /// Coalesces background GPS probe batch callbacks into a single debounced refresh.
    probe_refresh_pending: bool,
    /// Cells whose thumbnails arrived and need an incremental row/pin update.
    pending_thumb_cells: HashSet<usize>,
    /// Coalesces arriving thumbnail updates into a single incremental pass.
    thumb_flush_pending: bool,
    /// Coalesces rapid pan/zoom/tile-arrival/resize events into <= 60fps map renders.
    render_pending: bool,
    /// Debounces disk writes to settings.json during wheel zooming.
    persist_pending: bool,
    /// Most recently placed/repositioned photo path, kept on top if it joins a cluster.
    last_placed_path: Option<PathBuf>,
    remembered_cluster_active: HashMap<PathBuf, usize>,

    // Dock selection (paths)
    dock_selected: HashSet<PathBuf>,
    dock_anchor: Option<PathBuf>,

    // Reposition mode
    repositioning_row: Option<usize>,

    // Empty map context menu target
    map_menu_lat: f64,
    map_menu_lon: f64,
    map_menu_rows: Vec<usize>,

    // Undo stack
    undo_stack: Vec<GpsUndoAction>,
    toast_gen: u64,
}

static PROBE_REFRESH_QUEUED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static MAP_RT: RefCell<Option<Rc<RefCell<MapRuntime>>>> = const { RefCell::new(None) };
}

/// Called from `browser::show_thumb` when a single cell's thumbnail arrives,
/// updating only the matching pin / unlocated strip rows without rebuilding
/// the whole model or re-clustering.
pub(crate) fn notify_thumb_ready(app: &App, cell: usize) {
    if !app.get_map_open() {
        return;
    }
    MAP_RT.with(|rt_cell| {
        if let Some(rt) = rt_cell.borrow().as_ref().cloned() {
            let need_timer = {
                let mut rt_ref = rt.borrow_mut();
                rt_ref.pending_thumb_cells.insert(cell);
                if rt_ref.thumb_flush_pending {
                    false
                } else {
                    rt_ref.thumb_flush_pending = true;
                    true
                }
            };
            if need_timer {
                let app_w = app.as_weak();
                let rt_w = Rc::downgrade(&rt);
                Timer::single_shot(Duration::from_millis(100), move || {
                    let Some(rt_rc) = rt_w.upgrade() else {
                        return;
                    };
                    let cells = {
                        let mut rt_ref = rt_rc.borrow_mut();
                        rt_ref.thumb_flush_pending = false;
                        std::mem::take(&mut rt_ref.pending_thumb_cells)
                    };
                    if cells.is_empty() {
                        return;
                    }
                    let Some(app) = app_w.upgrade() else {
                        return;
                    };
                    if !app.get_map_open() {
                        return;
                    }
                    if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                        let st = state.borrow();
                        let mut rt_ref = rt_rc.borrow_mut();
                        flush_pending_thumbs(&st, &mut rt_ref, &cells);
                    }
                });
            }
        }
    });
}

fn flush_pending_thumbs(st: &State, rt: &mut MapRuntime, cells: &HashSet<usize>) {
    // 1. Incrementally update only affected rows in the Unlocated strip model.
    for (i, &row_idx) in rt.unlocated_rows.iter().enumerate() {
        let Some(&cell_idx) = st.views.shown.get(row_idx) else {
            continue;
        };
        if !cells.contains(&cell_idx) {
            continue;
        }
        if let Some(mut item) = rt.unlocated_model.row_data(i) {
            let (thumb, has_thumb) = thumb_image_for_cell(st, &mut rt.thumb_images, cell_idx);
            if has_thumb {
                item.thumb = thumb;
                item.has_thumb = true;
                rt.unlocated_model.set_row_data(i, item);
            }
        }
    }

    // 2. Incrementally update only affected pins in the Map pins model.
    let pin_count = rt.pins_model.row_count();
    for i in 0..pin_count {
        let Some(mut pin) = rt.pins_model.row_data(i) else {
            continue;
        };
        let Ok(row_idx) = usize::try_from(pin.row) else {
            continue;
        };
        let Some(&cell_idx) = st.views.shown.get(row_idx) else {
            continue;
        };
        if cells.contains(&cell_idx) {
            let (thumb, has_thumb) = thumb_image_for_cell(st, &mut rt.thumb_images, cell_idx);
            if has_thumb {
                pin.thumb = thumb;
                pin.has_thumb = true;
                rt.pins_model.set_row_data(i, pin);
            }
            continue;
        }
        // If a cluster pin still has no thumbnail, check if any other cluster member arrived.
        if !pin.has_thumb
            && pin.count > 1
            && let Some(cluster) = rt.clusters.iter().find(|c| c.id == pin.id)
        {
            for &m in &cluster.members {
                let Some(&mc) = st.views.shown.get(rt.geotagged[m].row_idx) else {
                    continue;
                };
                if cells.contains(&mc) {
                    let (thumb, has_thumb) = thumb_image_for_cell(st, &mut rt.thumb_images, mc);
                    if has_thumb {
                        pin.thumb = thumb;
                        pin.has_thumb = true;
                        rt.pins_model.set_row_data(i, pin);
                        break;
                    }
                }
            }
        }
    }
}

/// Called from `rebuild_browser` whenever the file list or filter changes,
/// so an open Map View stays in sync.
pub(crate) fn notify_view_changed(st: &mut State, app: &App) {
    if !app.get_map_open() {
        return;
    }
    MAP_RT.with(|cell| {
        if let Some(rt) = cell.borrow().as_ref().cloned() {
            let folder_changed = {
                let mut rt_ref = rt.borrow_mut();
                let changed = current_folder_key(st) != rt_ref.last_folder_key;
                if changed {
                    rt_ref.view_refresh_pending = false;
                    refresh_all(st, app, &mut rt_ref, true);
                } else if !rt_ref.view_refresh_pending {
                    rt_ref.view_refresh_pending = true;
                    let app_w = app.as_weak();
                    let rt_w = Rc::downgrade(&rt);
                    Timer::single_shot(Duration::from_millis(120), move || {
                        if let Some(rt_rc) = rt_w.upgrade() {
                            rt_rc.borrow_mut().view_refresh_pending = false;
                            if let Some(app) = app_w.upgrade()
                                && app.get_map_open()
                                && let Some(state) = STATE.with(|s| s.borrow().clone())
                            {
                                let mut st = state.borrow_mut();
                                let mut rt_ref = rt_rc.borrow_mut();
                                refresh_all(&mut st, &app, &mut rt_ref, false);
                            }
                        }
                    });
                }
                changed
            };
            if folder_changed {
                let unloaded: Vec<PathBuf> = st
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(fi, _)| !crate::rows::file_is_loaded(st, *fi))
                    .map(|(_, p)| p.clone())
                    .collect();
                let app_w = app.as_weak();
                let on_probe_done: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    schedule_refresh(app_w.clone());
                });
                let rt_ref = rt.borrow();
                rt_ref
                    .gps_cache
                    .probe_sidecar_gps(unloaded, Arc::clone(&on_probe_done));
                rt_ref
                    .gps_cache
                    .probe_missing(st.files.clone(), on_probe_done);
            }
        }
    });
}

fn schedule_render(app_weak: Weak<App>, rt: &Rc<RefCell<MapRuntime>>) {
    {
        let mut rt_ref = rt.borrow_mut();
        if rt_ref.render_pending {
            return;
        }
        rt_ref.render_pending = true;
    }
    let rt_w = Rc::downgrade(rt);
    Timer::single_shot(Duration::from_millis(16), move || {
        let Some(rt_rc) = rt_w.upgrade() else {
            return;
        };
        rt_rc.borrow_mut().render_pending = false;
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        if !app.get_map_open() {
            return;
        }
        if let Some(state) = STATE.with(|s| s.borrow().clone()) {
            let st = state.borrow();
            let mut rt_ref = rt_rc.borrow_mut();
            render_map_and_pins(&st, &app, &mut rt_ref);
        }
    });
}

fn schedule_persist_settings(rt: &Rc<RefCell<MapRuntime>>) {
    {
        let mut rt_ref = rt.borrow_mut();
        if rt_ref.persist_pending {
            return;
        }
        rt_ref.persist_pending = true;
    }
    let rt_w = Rc::downgrade(rt);
    Timer::single_shot(Duration::from_millis(400), move || {
        let Some(rt_rc) = rt_w.upgrade() else {
            return;
        };
        let mut rt_ref = rt_rc.borrow_mut();
        if !rt_ref.persist_pending {
            return;
        }
        rt_ref.persist_pending = false;
        if let Some(state) = STATE.with(|s| s.borrow().clone()) {
            let st = state.borrow();
            persist_settings(&st, &rt_ref);
        }
    });
}

fn schedule_refresh(app_weak: Weak<App>) {
    if PROBE_REFRESH_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        PROBE_REFRESH_QUEUED.store(false, Ordering::Release);
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        if !app.get_map_open() {
            return;
        }
        let Some(rt) = MAP_RT.with(|c| c.borrow().clone()) else {
            return;
        };
        {
            let mut rt_ref = rt.borrow_mut();
            if rt_ref.probe_refresh_pending {
                return;
            }
            rt_ref.probe_refresh_pending = true;
        }
        let app_w = app.as_weak();
        let rt_w = Rc::downgrade(&rt);
        Timer::single_shot(Duration::from_millis(120), move || {
            let Some(rt_rc) = rt_w.upgrade() else {
                return;
            };
            rt_rc.borrow_mut().probe_refresh_pending = false;
            let Some(app) = app_w.upgrade() else {
                return;
            };
            if !app.get_map_open() {
                return;
            }
            if let Some(state) = STATE.with(|s| s.borrow().clone()) {
                let mut st = state.borrow_mut();
                let mut rt_ref = rt_rc.borrow_mut();
                let allow_fit = !rt_ref.has_initial_fit || rt_ref.pending_focus_path.is_some();
                refresh_all(&mut st, &app, &mut rt_ref, allow_fit);
            }
        });
    });
}

fn show_toast(app: &App, rt: &mut MapRuntime, msg: String) {
    rt.toast_gen = rt.toast_gen.wrapping_add(1);
    let toast_id = rt.toast_gen;
    app.set_map_toast_text(SharedString::from(msg));
    let app_weak = app.as_weak();
    let rt_weak = MAP_RT.with(|c| c.borrow().as_ref().map(Rc::downgrade));
    Timer::single_shot(Duration::from_secs(3), move || {
        let Some(app) = app_weak.upgrade() else {
            return;
        };
        if let Some(rt_rc) = rt_weak.and_then(|w| w.upgrade())
            && rt_rc.borrow().toast_gen == toast_id
        {
            app.set_map_toast_text(SharedString::new());
        }
    });
}

fn is_raw_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "webp" | "heic" | "heif" | "avif"
    )
}

fn thumb_image_for_cell(
    st: &State,
    cache: &mut HashMap<usize, (usize, usize, Image)>,
    cell: usize,
) -> (Image, bool) {
    if let Some(Some((w, h, rgb))) = st.views.thumb_base.get(cell)
        && *w > 0
        && *h > 0
        && rgb.len() == (*w as usize) * (*h as usize) * 3
    {
        let ptr = rgb.as_ptr() as usize;
        let len = rgb.len();
        if let Some((cp, cl, img)) = cache.get(&cell)
            && *cp == ptr
            && *cl == len
        {
            return (img.clone(), true);
        }
        let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(rgb, *w, *h);
        let img = Image::from_rgb8(buf);
        cache.insert(cell, (ptr, len, img.clone()));
        return (img, true);
    }
    cache.remove(&cell);
    (Image::default(), false)
}

fn effective_gps(
    st: &State,
    file_idx: usize,
    gps_cache: &NativeGpsCache,
) -> (Option<GpsCoord>, bool, bool) {
    let path = &st.files[file_idx];
    let native = gps_cache.get(path).flatten();
    let has_native = native.is_some();
    let mem_gps = st
        .sidecars
        .get(file_idx)
        .map(|s| s.meta.gps)
        .unwrap_or(GpsEdit::None);
    let sidecar_gps = if crate::rows::file_is_loaded(st, file_idx) || mem_gps != GpsEdit::None {
        mem_gps
    } else {
        gps_cache.get_sidecar_gps(path).unwrap_or(GpsEdit::None)
    };

    match sidecar_gps {
        GpsEdit::Set(coord) => (Some(coord), has_native, true),
        GpsEdit::Removed => (None, has_native, has_native),
        GpsEdit::None => (native, has_native, false),
    }
}

fn format_coords(lat: f64, lon: f64) -> String {
    format!("{lat:.5}°, {lon:.5}°")
}

fn exif_summary_for_file(st: &State, file_idx: usize) -> String {
    let Some(reader) = st.views.index_reader.as_ref() else {
        return String::new();
    };
    let Some(Some(id)) = st.views.index_ids.get(file_idx) else {
        return String::new();
    };
    let Ok(Some(row)) = reader.by_id(*id) else {
        return String::new();
    };
    let exposure = row
        .exif
        .shot()
        .summary(&row.exif.make, &row.exif.model)
        .exposure;
    if !exposure.is_empty() {
        return exposure;
    }
    row.exif.taken.unwrap_or_default()
}

fn current_folder_key(st: &State) -> Option<PathBuf> {
    st.files
        .first()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn selected_path_set(st: &State, rt: &MapRuntime) -> HashSet<PathBuf> {
    let mut set = HashSet::new();
    for &c in &st.views.picked {
        if let Some(cell) = st.cells.get(c)
            && let Some(p) = st.files.get(cell.file)
        {
            set.insert(p.clone());
        }
    }
    if let Some(c) = st.current
        && let Some(cell) = st.cells.get(c)
        && let Some(p) = st.files.get(cell.file)
    {
        set.insert(p.clone());
    }
    for p in &rt.dock_selected {
        set.insert(p.clone());
    }
    set
}

fn active_path(st: &State) -> Option<PathBuf> {
    st.current
        .and_then(|c| st.cells.get(c))
        .and_then(|cell| st.files.get(cell.file))
        .cloned()
}

fn refresh_all(st: &mut State, app: &App, rt: &mut MapRuntime, allow_initial_fit: bool) {
    let folder = current_folder_key(st);
    if folder != rt.last_folder_key {
        rt.last_folder_key = folder;
        rt.has_initial_fit = false;
        rt.dock_selected.clear();
        rt.dock_anchor = None;
        rt.repositioning_row = None;
        rt.undo_stack.clear();
        rt.remembered_cluster_active.clear();
        rt.last_placed_path = None;
        rt.exif_cache.clear();
        rt.thumb_images.clear();
        app.set_map_repositioning(false);
        app.set_map_repositioning_name(SharedString::new());
        app.set_map_menu_open(false);
        app.set_map_pin_menu_open(false);
    }

    // Partition shown rows into geotagged vs unlocated (deduplicating by file index
    // so virtual versions of the same file don't create duplicate map pins).
    let mut geotagged = Vec::new();
    let mut unlocated_rows = Vec::new();
    let mut seen_files = HashSet::new();

    for (row_idx, &cell_idx) in st.views.shown.iter().enumerate() {
        let Some(cell) = st.cells.get(cell_idx) else {
            continue;
        };
        let file_idx = cell.file;
        if !seen_files.insert(file_idx) {
            continue;
        }
        let Some(path) = st.files.get(file_idx) else {
            continue;
        };
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let (gps, has_native, is_modified) = effective_gps(st, file_idx, &rt.gps_cache);
        if let Some(coord) = gps {
            geotagged.push(GeotaggedItem {
                row_idx,
                path: path.clone(),
                filename,
                lat: coord.lat(),
                lon: coord.lon(),
                is_raw: is_raw_path(path),
                has_native_gps: has_native,
                is_gps_modified: is_modified,
            });
        } else {
            unlocated_rows.push(row_idx);
        }
    }

    let total_count = geotagged.len() + unlocated_rows.len();

    // Center on the last selected photo (from Library or Map) whenever it has GPS,
    // preserving the persisted zoom level across sessions.
    if let Some(target) = rt.pending_focus_path.as_ref()
        && let Some(sel) = geotagged.iter().find(|g| &g.path == target)
    {
        rt.center_lat = sel.lat;
        rt.center_lon = sel.lon;
        rt.zoom = rt.saved_zoom.unwrap_or(16.0).clamp(MIN_ZOOM, MAX_ZOOM);
        rt.has_initial_fit = true;
        rt.pending_focus_path = None;
    } else if (allow_initial_fit || !rt.has_initial_fit)
        && !geotagged.is_empty()
        && !rt.has_initial_fit
    {
        rt.has_initial_fit = true;
        let act = active_path(st);
        if let Some(sel) = act
            .as_ref()
            .and_then(|ap| geotagged.iter().find(|g| &g.path == ap))
        {
            rt.center_lat = sel.lat;
            rt.center_lon = sel.lon;
            rt.zoom = rt.saved_zoom.unwrap_or(16.0).clamp(MIN_ZOOM, MAX_ZOOM);
        } else {
            let coords: Vec<(f64, f64)> = geotagged.iter().map(|g| (g.lat, g.lon)).collect();
            let (clat, clon, z) = fit_bounds(&coords, rt.viewport_w, rt.viewport_h, 60.0, 16.0);
            rt.center_lat = clat;
            rt.center_lon = clon;
            rt.zoom = rt.saved_zoom.unwrap_or(z).clamp(MIN_ZOOM, MAX_ZOOM);
        }
    }

    rt.geotagged = geotagged;
    rt.unlocated_rows = unlocated_rows;

    // Keep dock_selected restricted to currently unlocated photos.
    let unlocated_paths: HashSet<PathBuf> = rt
        .unlocated_rows
        .iter()
        .filter_map(|&r| st.views.shown.get(r))
        .filter_map(|&c| st.cells.get(c))
        .filter_map(|cell| st.files.get(cell.file))
        .cloned()
        .collect();
    rt.dock_selected.retain(|p| unlocated_paths.contains(p));

    app.set_map_total_count(total_count as i32);
    app.set_map_geotagged_count(rt.geotagged.len() as i32);
    app.set_map_unlocated_count(rt.unlocated_rows.len() as i32);
    app.set_map_can_undo(!rt.undo_stack.is_empty());
    app.set_map_all_dock_selected(
        !rt.unlocated_rows.is_empty() && rt.dock_selected.len() == rt.unlocated_rows.len(),
    );

    let sel_set = selected_path_set(st, rt);
    app.set_map_selected_count(sel_set.len() as i32);

    // Update unlocated dock model in place so active drag TouchAreas are never destroyed
    // by background thumbnail arrivals.
    let mut dock_items: Vec<UnlocatedPhotoItem> = Vec::with_capacity(rt.unlocated_rows.len());
    for &row_idx in &rt.unlocated_rows {
        let Some(&cell_idx) = st.views.shown.get(row_idx) else {
            continue;
        };
        let Some(cell) = st.cells.get(cell_idx) else {
            continue;
        };
        let Some(path) = st.files.get(cell.file) else {
            continue;
        };
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (thumb, has_thumb) = thumb_image_for_cell(st, &mut rt.thumb_images, cell_idx);
        let exif_line = rt
            .exif_cache
            .entry(cell.file)
            .or_insert_with(|| exif_summary_for_file(st, cell.file))
            .clone();
        dock_items.push(UnlocatedPhotoItem {
            row: row_idx as i32,
            filename: SharedString::from(filename),
            exif_line: SharedString::from(exif_line),
            thumb,
            has_thumb,
            selected: rt.dock_selected.contains(path),
            is_raw: is_raw_path(path),
        });
    }

    let cur_len = rt.unlocated_model.row_count();
    let new_len = dock_items.len();
    for (i, item) in dock_items.into_iter().enumerate() {
        if i < cur_len {
            rt.unlocated_model.set_row_data(i, item);
        } else {
            rt.unlocated_model.push(item);
        }
    }
    while rt.unlocated_model.row_count() > new_len {
        rt.unlocated_model
            .remove(rt.unlocated_model.row_count() - 1);
    }

    render_map_and_pins(st, app, rt);
}

fn render_map_and_pins(st: &State, _app: &App, rt: &mut MapRuntime) {
    let w = (rt.viewport_w.round() as u32).max(1);
    let h = (rt.viewport_h.round() as u32).max(1);

    let map_key = (
        rt.style,
        rt.center_lat.to_bits(),
        rt.center_lon.to_bits(),
        rt.zoom.to_bits(),
        w,
        h,
        rt.tiles.version(),
    );
    if rt.last_map_key != Some(map_key) {
        rt.last_map_key = Some(map_key);
        let visible = rt.tiles.visible_tiles(
            rt.style,
            rt.center_lat,
            rt.center_lon,
            rt.zoom,
            rt.viewport_w,
            rt.viewport_h,
        );
        let cur_tiles = rt.tiles_model.row_count();
        let new_tiles = visible.len();
        for (i, t) in visible.into_iter().enumerate() {
            let item = MapTileItem {
                x: t.x,
                y: t.y,
                size: t.size,
                img: t.img,
            };
            if i < cur_tiles {
                rt.tiles_model.set_row_data(i, item);
            } else {
                rt.tiles_model.push(item);
            }
        }
        while rt.tiles_model.row_count() > new_tiles {
            rt.tiles_model.remove(rt.tiles_model.row_count() - 1);
        }
    }

    let sel_set = selected_path_set(st, rt);
    let act = active_path(st);
    rt.clusters = cluster_markers(
        &rt.geotagged,
        rt.center_lat,
        rt.center_lon,
        rt.zoom,
        rt.viewport_w,
        rt.viewport_h,
        &sel_set,
        act.as_deref(),
        rt.last_placed_path.as_deref(),
        &rt.remembered_cluster_active,
    );

    let mut pins: Vec<MapPinItem> = Vec::with_capacity(rt.clusters.len());
    for c in &rt.clusters {
        let active_member = c.members[c.active_idx.min(c.members.len() - 1)];
        let item = &rt.geotagged[active_member];
        let cell_idx = st.views.shown.get(item.row_idx).copied().unwrap_or(0);
        let (mut thumb, mut has_thumb) = thumb_image_for_cell(st, &mut rt.thumb_images, cell_idx);

        // If active cluster member has no thumb yet, fall back to any member that does.
        if !has_thumb && c.members.len() > 1 {
            for &m in &c.members {
                let mc = st
                    .views
                    .shown
                    .get(rt.geotagged[m].row_idx)
                    .copied()
                    .unwrap_or(0);
                let (t, ok) = thumb_image_for_cell(st, &mut rt.thumb_images, mc);
                if ok {
                    thumb = t;
                    has_thumb = true;
                    break;
                }
            }
        }

        let is_selected = c
            .members
            .iter()
            .any(|&m| sel_set.contains(&rt.geotagged[m].path));
        let badge = if c.members.len() > 1 {
            format!("{}/{}", c.active_idx + 1, c.members.len())
        } else {
            String::new()
        };

        pins.push(MapPinItem {
            id: c.id,
            row: item.row_idx as i32,
            x: c.screen_x,
            y: c.screen_y,
            count: c.members.len() as i32,
            badge: SharedString::from(badge),
            filename: SharedString::from(item.filename.clone()),
            coords_text: SharedString::from(format_coords(item.lat, item.lon)),
            thumb,
            has_thumb,
            selected: is_selected,
            is_raw: item.is_raw,
            has_native_gps: item.has_native_gps,
            is_gps_modified: item.is_gps_modified,
        });
    }

    // Draw selected pins last so they sit above unselected ones.
    pins.sort_by_key(|p| p.selected);

    let cur_pins = rt.pins_model.row_count();
    let new_pins = pins.len();
    for (i, pin) in pins.into_iter().enumerate() {
        if i < cur_pins {
            rt.pins_model.set_row_data(i, pin);
        } else {
            rt.pins_model.push(pin);
        }
    }
    while rt.pins_model.row_count() > new_pins {
        rt.pins_model.remove(rt.pins_model.row_count() - 1);
    }
}

/// Load every file in `file_indices` from disk before mutating its sidecar,
/// using `rows::load_frames` so multi-photo geotagging reads sidecars in
/// parallel on the rayon pool instead of sequentially on the UI thread.
fn load_files_parallel(st: &mut State, app: &App, file_indices: &[usize]) -> Vec<usize> {
    if file_indices.len() <= 1 {
        return file_indices
            .iter()
            .copied()
            .filter(|&fi| crate::rows::load_file(st, app, fi))
            .collect();
    }
    let mut file_to_cell: HashMap<usize, usize> = HashMap::with_capacity(file_indices.len());
    for (ci, cell) in st.cells.iter().enumerate() {
        file_to_cell.entry(cell.file).or_insert(ci);
    }
    let mut cells = Vec::with_capacity(file_indices.len());
    let mut fallback = Vec::new();
    for &fi in file_indices {
        if let Some(&ci) = file_to_cell.get(&fi) {
            cells.push(ci);
        } else {
            fallback.push(fi);
        }
    }
    let loaded_cells = crate::rows::load_frames(st, app, &cells);
    let mut loaded_files: Vec<usize> = loaded_cells
        .into_iter()
        .filter_map(|ci| st.cells.get(ci).map(|c| c.file))
        .collect();
    for fi in fallback {
        if crate::rows::load_file(st, app, fi) {
            loaded_files.push(fi);
        }
    }
    loaded_files
}

fn apply_gps_to_files(
    st: &mut State,
    app: &App,
    rt: &mut MapRuntime,
    file_indices: &[usize],
    edit: GpsEdit,
    record_undo: bool,
    custom_toast: Option<String>,
) {
    if file_indices.is_empty() {
        return;
    }

    // Ensure each target file's sidecar is loaded from disk (or marked read when
    // no .gcd exists yet) before mutating meta.gps, reading multiple files in
    // parallel on the rayon pool so multi-photo geotagging never stalls the UI.
    let loaded_indices = load_files_parallel(st, app, file_indices);
    if loaded_indices.is_empty() {
        return;
    }

    let had_prev_gps = loaded_indices
        .iter()
        .any(|&fi| effective_gps(st, fi, &rt.gps_cache).0.is_some());

    if record_undo {
        let items: Vec<GpsUndoItem> = loaded_indices
            .iter()
            .filter_map(|&fi| {
                let path = st.files.get(fi)?.clone();
                let previous_edit = st
                    .sidecars
                    .get(fi)
                    .map(|s| s.meta.gps)
                    .unwrap_or(GpsEdit::None);
                Some(GpsUndoItem {
                    path,
                    previous_edit,
                })
            })
            .collect();
        if !items.is_empty() {
            rt.undo_stack.push(GpsUndoAction { items });
        }
    }

    let mut changed_files = Vec::new();
    for &fi in &loaded_indices {
        if let Some(sc) = st.sidecars.get_mut(fi)
            && sc.meta.gps != edit
        {
            sc.meta.gps = edit;
            changed_files.push(fi);
        }
        if let Some(p) = st.files.get(fi) {
            rt.dock_selected.remove(p);
            rt.gps_cache.set_sidecar_gps(p.clone(), edit);
        }
    }

    if matches!(edit, GpsEdit::Set(_)) {
        rt.last_placed_path = loaded_indices
            .first()
            .and_then(|&fi| st.files.get(fi).cloned());
    }

    if !changed_files.is_empty() {
        sidecars::write_files(st, &changed_files);
    }

    refresh_all(st, app, rt, false);

    let count = file_indices.len();
    let msg = if let Some(custom) = custom_toast {
        custom
    } else {
        match edit {
            GpsEdit::Set(_) if had_prev_gps => {
                if count == 1 {
                    tr!("Photo repositioned successfully")
                } else {
                    tr!("{} photos repositioned successfully", count)
                }
            }
            GpsEdit::Set(_) => {
                if count == 1 {
                    tr!("Photo geotagged successfully")
                } else {
                    tr!("Successfully geotagged {} photos", count)
                }
            }
            GpsEdit::Removed => {
                if count == 1 {
                    tr!("GPS coordinates removed")
                } else {
                    tr!("GPS coordinates removed for {} photos", count)
                }
            }
            GpsEdit::None => {
                if count == 1 {
                    tr!("Restored original camera GPS coordinates")
                } else {
                    tr!(
                        "Restored original camera GPS coordinates for {} photos",
                        count
                    )
                }
            }
        }
    };
    show_toast(app, rt, msg);
}

fn persist_settings(st: &State, rt: &MapRuntime) {
    if let Some(file) = &st.window.settings_file {
        let style = rt.style.as_str().to_string();
        let show_thumbs = rt.show_thumbnails;
        let dock_open = rt.dock_open;
        let dock_width = rt.dock_width;
        let map_zoom = rt.saved_zoom;
        settings::Settings::change_at(file, |kept| {
            kept.map_style = style;
            kept.map_show_thumbnails = show_thumbs;
            kept.map_dock_open = dock_open;
            kept.map_dock_width = dock_width;
            kept.map_zoom = map_zoom;
        });
    }
}

fn persist_last_file(st: &mut State) {
    st.culling.owed = None;
    if let Some(file) = &st.window.settings_file
        && let Some(active) = active_path(st)
    {
        let canonical = std::fs::canonicalize(&active)
            .unwrap_or(active)
            .to_string_lossy()
            .into_owned();
        settings::Settings::change_at(file, |kept| {
            kept.shared.last_file = canonical;
        });
    }
}

/// Install all Map View callbacks onto `app`.
pub(crate) fn install(app: &App, state: &Rc<Shared>, _worker: &Rc<Worker>) {
    let (init_style, init_thumbs, init_dock_open, init_dock_w, init_zoom) = {
        let st = state.borrow();
        let loaded = st
            .window
            .settings_file
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<settings::Settings>(&s).ok())
            .unwrap_or_default();
        (
            MapStyle::parse(&loaded.map_style),
            loaded.map_show_thumbnails,
            loaded.map_dock_open,
            loaded.map_dock_width.clamp(120.0, 440.0),
            loaded.map_zoom.map(|z| z.clamp(MIN_ZOOM, MAX_ZOOM)),
        )
    };

    let app_weak_tiles = app.as_weak();
    let tile_repaint_queued = Arc::new(AtomicBool::new(false));

    let tile_notifier: Arc<dyn Fn() + Send + Sync> = {
        let queued = Arc::clone(&tile_repaint_queued);
        Arc::new(move || {
            if queued.swap(true, Ordering::AcqRel) {
                return;
            }
            let app_weak = app_weak_tiles.clone();
            let queued_inner = Arc::clone(&queued);
            let _ = slint::invoke_from_event_loop(move || {
                queued_inner.store(false, Ordering::Release);
                let Some(app) = app_weak.upgrade() else {
                    return;
                };
                if !app.get_map_open() {
                    return;
                }
                if let Some(rt) = MAP_RT.with(|c| c.borrow().clone()) {
                    schedule_render(app.as_weak(), &rt);
                }
            });
        })
    };

    let unlocated_model = Rc::new(VecModel::<UnlocatedPhotoItem>::default());
    app.set_map_unlocated(ModelRc::from(unlocated_model.clone()));
    let pins_model = Rc::new(VecModel::<MapPinItem>::default());
    app.set_map_pins(ModelRc::from(pins_model.clone()));
    let tiles_model = Rc::new(VecModel::<MapTileItem>::default());
    app.set_map_tiles(ModelRc::from(tiles_model.clone()));

    let rt = Rc::new(RefCell::new(MapRuntime {
        tiles: TileManager::new(tile_notifier),
        gps_cache: NativeGpsCache::load(),
        style: init_style,
        show_thumbnails: init_thumbs,
        dock_open: init_dock_open,
        dock_width: init_dock_w,
        center_lat: 20.0,
        center_lon: 0.0,
        zoom: init_zoom.unwrap_or(2.0),
        saved_zoom: init_zoom,
        pending_focus_path: None,
        viewport_w: 1000.0,
        viewport_h: 700.0,
        has_initial_fit: false,
        last_folder_key: None,
        geotagged: Vec::new(),
        clusters: Vec::new(),
        unlocated_rows: Vec::new(),
        unlocated_model,
        pins_model,
        tiles_model,
        thumb_images: HashMap::new(),
        exif_cache: HashMap::new(),
        last_map_key: None,
        view_refresh_pending: false,
        probe_refresh_pending: false,
        pending_thumb_cells: HashSet::new(),
        thumb_flush_pending: false,
        render_pending: false,
        persist_pending: false,
        last_placed_path: None,
        remembered_cluster_active: HashMap::new(),
        dock_selected: HashSet::new(),
        dock_anchor: None,
        repositioning_row: None,
        map_menu_lat: 0.0,
        map_menu_lon: 0.0,
        map_menu_rows: Vec::new(),
        undo_stack: Vec::new(),
        toast_gen: 0,
    }));

    MAP_RT.with(|cell| *cell.borrow_mut() = Some(rt.clone()));

    app.set_map_tile_style(SharedString::from(init_style.as_str()));
    app.set_map_attribution(SharedString::from(init_style.attribution()));
    app.set_map_show_thumbnails(init_thumbs);
    app.set_map_dock_open(init_dock_open);
    app.set_map_dock_width(init_dock_w);

    // 1. Opened / Closed
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_opened(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let (paths_to_probe, unloaded_paths) = {
                let mut st = state.borrow_mut();
                if let Some(fi) = st.current.and_then(|c| st.cells.get(c)).map(|c| c.file)
                    && !crate::rows::file_is_loaded(&st, fi)
                {
                    let _ = crate::rows::load_file(&mut st, &app, fi);
                }
                let mut rt_ref = rt.borrow_mut();
                rt_ref.pending_focus_path = active_path(&st);
                refresh_all(&mut st, &app, &mut rt_ref, true);
                let unloaded: Vec<PathBuf> = st
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(fi, _)| !crate::rows::file_is_loaded(&st, *fi))
                    .map(|(_, p)| p.clone())
                    .collect();
                (st.files.clone(), unloaded)
            };

            let app_w = app.as_weak();
            let on_probe_done: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                schedule_refresh(app_w.clone());
            });
            let rt_ref = rt.borrow();
            rt_ref
                .gps_cache
                .probe_sidecar_gps(unloaded_paths, Arc::clone(&on_probe_done));
            rt_ref
                .gps_cache
                .probe_missing(paths_to_probe, on_probe_done);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_closed(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut rt = rt.borrow_mut();
            if rt.persist_pending {
                rt.persist_pending = false;
                let st = state.borrow();
                persist_settings(&st, &rt);
            }
            rt.repositioning_row = None;
            app.set_map_repositioning(false);
            app.set_map_menu_open(false);
            app.set_map_pin_menu_open(false);
        });
    }

    // 2. Viewport resize (coalesced to <= 60fps so DragEdge resize never stalls)
    {
        let (rt, app_weak) = (rt.clone(), app.as_weak());
        app.on_map_viewport_resized(move |w, h| {
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            let changed = {
                let mut rt_ref = rt.borrow_mut();
                let nw = f64::from(w);
                let nh = f64::from(h);
                if (nw - rt_ref.viewport_w).abs() < 0.5 && (nh - rt_ref.viewport_h).abs() < 0.5 {
                    false
                } else {
                    rt_ref.viewport_w = nw;
                    rt_ref.viewport_h = nh;
                    true
                }
            };
            if changed {
                schedule_render(app_weak.clone(), &rt);
            }
        });
    }

    // 3. Pan & Zoom (coalesced to <= 60fps so fast mouse/wheel moves never stall)
    {
        let (rt, app_weak) = (rt.clone(), app.as_weak());
        app.on_map_pan_by(move |dx, dy| {
            {
                let mut rt_ref = rt.borrow_mut();
                let (cx, cy) =
                    lat_lon_to_world_px(rt_ref.center_lat, rt_ref.center_lon, rt_ref.zoom);
                let (nlat, nlon) =
                    world_px_to_lat_lon(cx - f64::from(dx), cy - f64::from(dy), rt_ref.zoom);
                rt_ref.center_lat = clamp_lat(nlat);
                rt_ref.center_lon = normalize_lon(nlon);
            }
            schedule_render(app_weak.clone(), &rt);
        });
    }

    {
        let (rt, app_weak) = (rt.clone(), app.as_weak());
        app.on_map_zoom_at(move |mx, my, delta| {
            let changed = {
                let mut rt_ref = rt.borrow_mut();
                let step = if delta > 0.0 { 1.0 } else { -1.0 };
                let new_zoom = (rt_ref.zoom + step).round().clamp(MIN_ZOOM, MAX_ZOOM);
                if (new_zoom - rt_ref.zoom).abs() < 1e-4 {
                    false
                } else {
                    // Keep geographic point under cursor stationary while zooming.
                    let (lat_under, lon_under) = screen_to_lat_lon(
                        f64::from(mx),
                        f64::from(my),
                        rt_ref.center_lat,
                        rt_ref.center_lon,
                        rt_ref.zoom,
                        rt_ref.viewport_w,
                        rt_ref.viewport_h,
                    );
                    rt_ref.zoom = new_zoom;
                    rt_ref.saved_zoom = Some(rt_ref.zoom);
                    let (wx, wy) = lat_lon_to_world_px(lat_under, lon_under, rt_ref.zoom);
                    let new_cx = wx - (f64::from(mx) - rt_ref.viewport_w * 0.5);
                    let new_cy = wy - (f64::from(my) - rt_ref.viewport_h * 0.5);
                    let (nlat, nlon) = world_px_to_lat_lon(new_cx, new_cy, rt_ref.zoom);
                    rt_ref.center_lat = clamp_lat(nlat);
                    rt_ref.center_lon = normalize_lon(nlon);
                    true
                }
            };
            if changed {
                schedule_persist_settings(&rt);
                schedule_render(app_weak.clone(), &rt);
            }
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_zoom_step(move |dir| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            let new_zoom = (rt.zoom + f64::from(dir)).round().clamp(MIN_ZOOM, MAX_ZOOM);
            if (new_zoom - rt.zoom).abs() < 1e-4 {
                return;
            }
            rt.zoom = new_zoom;
            rt.saved_zoom = Some(rt.zoom);
            persist_settings(&st, &rt);
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    // 4. Fit Bounds
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_fit_bounds(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            if rt.geotagged.is_empty() {
                return;
            }
            let coords: Vec<(f64, f64)> = rt.geotagged.iter().map(|g| (g.lat, g.lon)).collect();
            let (clat, clon, z) = fit_bounds(&coords, rt.viewport_w, rt.viewport_h, 60.0, 16.0);
            rt.center_lat = clat;
            rt.center_lon = clon;
            rt.zoom = z.floor().clamp(MIN_ZOOM, 16.0);
            rt.saved_zoom = Some(rt.zoom);
            persist_settings(&st, &rt);
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    // 5. Style, Thumbnails toggle, Dock toggle, Dock resize
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_style_changed(move |style_str| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            rt.style = MapStyle::parse(style_str.as_str());
            app.set_map_tile_style(SharedString::from(rt.style.as_str()));
            app.set_map_attribution(SharedString::from(rt.style.attribution()));
            persist_settings(&st, &rt);
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_toggle_thumbnails(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            rt.show_thumbnails = !rt.show_thumbnails;
            app.set_map_show_thumbnails(rt.show_thumbnails);
            persist_settings(&st, &rt);
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_toggle_dock(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            rt.dock_open = !rt.dock_open;
            persist_settings(&st, &rt);
            app.set_map_dock_open(rt.dock_open);
        });
    }

    {
        let (state, rt) = (state.clone(), rt.clone());
        app.on_map_dock_width_committed(move |w| {
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            rt.dock_width = w.clamp(120.0, 440.0);
            persist_settings(&st, &rt);
        });
    }

    // 6. Undo GPS (Ctrl+Z)
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_undo_gps(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(action) = rt.undo_stack.pop() else {
                return;
            };
            let targets: Vec<(usize, PathBuf, GpsEdit)> = action
                .items
                .into_iter()
                .filter_map(|item| {
                    let fi = st.files.iter().position(|p| p == &item.path)?;
                    Some((fi, item.path, item.previous_edit))
                })
                .collect();
            let target_indices: Vec<usize> = targets.iter().map(|(fi, _, _)| *fi).collect();
            let loaded: HashSet<usize> = load_files_parallel(&mut st, &app, &target_indices)
                .into_iter()
                .collect();
            let mut changed_files = Vec::new();
            for (fi, path, previous_edit) in targets {
                if loaded.contains(&fi)
                    && let Some(sc) = st.sidecars.get_mut(fi)
                {
                    sc.meta.gps = previous_edit;
                    rt.gps_cache.set_sidecar_gps(path, previous_edit);
                    changed_files.push(fi);
                }
            }
            if !changed_files.is_empty() {
                sidecars::write_files(&mut st, &changed_files);
            }
            refresh_all(&mut st, &app, &mut rt, false);
            show_toast(&app, &mut rt, tr!("GPS change undone"));
        });
    }

    // 7. Pin click / Double-click (open in Develop) / Cluster wheel & stack step
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_clicked(move |row, ctrl, shift| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            {
                let mut rt = rt.borrow_mut();
                rt.dock_selected.clear();
                rt.dock_anchor = None;
                rt.repositioning_row = None;
                app.set_map_repositioning(false);
            }
            app.invoke_frame_clicked(row, ctrl, shift);
            let mut st = state.borrow_mut();
            persist_last_file(&mut st);
            let mut rt = rt.borrow_mut();
            refresh_all(&mut st, &app, &mut rt, false);
        });
    }

    {
        let app_weak = app.as_weak();
        app.on_map_photo_activated(move |row| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.invoke_select(row);
            app.set_map_open(false);
            app.set_grid_open(false);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_cluster_wheel(move |cluster_id, delta| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let next_row = {
                let mut rt = rt.borrow_mut();
                let Some(cluster) = rt.clusters.iter_mut().find(|c| c.id == cluster_id) else {
                    return;
                };
                if cluster.members.len() <= 1 {
                    return;
                }
                let n = cluster.members.len();
                let step: isize = if delta > 0.0 { 1 } else { -1 };
                let next_idx =
                    ((cluster.active_idx as isize + step).rem_euclid(n as isize)) as usize;
                cluster.active_idx = next_idx;
                let first_member = cluster.members[0];
                let active_member = cluster.members[next_idx];
                let first_path = rt.geotagged[first_member].path.clone();
                let row = rt.geotagged[active_member].row_idx as i32;
                rt.last_placed_path = None;
                rt.remembered_cluster_active.insert(first_path, next_idx);
                row
            };
            app.invoke_select(next_row);
            let mut st = state.borrow_mut();
            persist_last_file(&mut st);
            let mut rt = rt.borrow_mut();
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_cluster_step(move |cluster_id, step| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let next_row = {
                let mut rt = rt.borrow_mut();
                let Some(cluster) = rt.clusters.iter_mut().find(|c| c.id == cluster_id) else {
                    return;
                };
                if cluster.members.len() <= 1 {
                    return;
                }
                let n = cluster.members.len();
                let next_idx = (cluster.active_idx + step.max(1) as usize) % n;
                cluster.active_idx = next_idx;
                let first_member = cluster.members[0];
                let active_member = cluster.members[next_idx];
                let first_path = rt.geotagged[first_member].path.clone();
                let row = rt.geotagged[active_member].row_idx as i32;
                rt.last_placed_path = None;
                rt.remembered_cluster_active.insert(first_path, next_idx);
                row
            };
            app.invoke_select(next_row);
            let mut st = state.borrow_mut();
            persist_last_file(&mut st);
            let mut rt = rt.borrow_mut();
            render_map_and_pins(&st, &app, &mut rt);
        });
    }

    // 8. Pin drag & drop onto map
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_dropped(move |row, drop_x, drop_y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(file_idx) = st.cells.get(cell_idx).map(|c| c.file) else {
                return;
            };
            let (lat, lon) = screen_to_lat_lon(
                f64::from(drop_x),
                f64::from(drop_y),
                rt.center_lat,
                rt.center_lon,
                rt.zoom,
                rt.viewport_w,
                rt.viewport_h,
            );
            let Some(coord) = GpsCoord::from_degrees(lat, lon) else {
                return;
            };

            // If dragged photo is part of a multi-selection, move all selected photos together.
            let sel_set = selected_path_set(&st, &rt);
            let dragged_path = &st.files[file_idx];
            let target_files: Vec<usize> = if sel_set.contains(dragged_path) && sel_set.len() > 1 {
                st.files
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| sel_set.contains(*p))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                vec![file_idx]
            };

            apply_gps_to_files(
                &mut st,
                &app,
                &mut rt,
                &target_files,
                GpsEdit::Set(coord),
                true,
                None,
            );
        });
    }

    // 9. Pin context menu & actions (Reposition, Revert, Remove)
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_context_menu(move |row, sx, sy| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let rt = rt.borrow();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(item) = rt.geotagged.iter().find(|g| g.row_idx == row_u) else {
                return;
            };
            let _ = &st;
            app.set_map_menu_open(false);
            app.set_map_pin_menu_row(row);
            app.set_map_pin_menu_x(sx);
            app.set_map_pin_menu_y(sy);
            app.set_map_pin_menu_filename(SharedString::from(item.filename.clone()));
            app.set_map_pin_menu_coords(SharedString::from(format_coords(item.lat, item.lon)));
            app.set_map_pin_menu_can_revert(item.is_gps_modified || item.has_native_gps);
            app.set_map_pin_menu_open(true);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_reposition_start(move |row| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let filename = st
                .views
                .shown
                .get(row_u)
                .and_then(|&c| st.cells.get(c))
                .and_then(|cell| st.files.get(cell.file))
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            rt.dock_selected.clear();
            rt.repositioning_row = Some(row_u);
            app.set_map_repositioning(true);
            app.set_map_repositioning_name(SharedString::from(filename));
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_reposition_click(move |mx, my| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = rt.repositioning_row.take() else {
                return;
            };
            app.set_map_repositioning(false);
            app.set_map_repositioning_name(SharedString::new());
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(file_idx) = st.cells.get(cell_idx).map(|c| c.file) else {
                return;
            };
            let (lat, lon) = screen_to_lat_lon(
                f64::from(mx),
                f64::from(my),
                rt.center_lat,
                rt.center_lon,
                rt.zoom,
                rt.viewport_w,
                rt.viewport_h,
            );
            if let Some(coord) = GpsCoord::from_degrees(lat, lon) {
                apply_gps_to_files(
                    &mut st,
                    &app,
                    &mut rt,
                    &[file_idx],
                    GpsEdit::Set(coord),
                    true,
                    None,
                );
            }
        });
    }

    {
        let (rt, app_weak) = (rt.clone(), app.as_weak());
        app.on_map_reposition_cancel(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            rt.borrow_mut().repositioning_row = None;
            app.set_map_repositioning(false);
            app.set_map_repositioning_name(SharedString::new());
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_revert_gps(move |row| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(file_idx) = st.cells.get(cell_idx).map(|c| c.file) else {
                return;
            };
            let has_native = rt.gps_cache.get(&st.files[file_idx]).flatten().is_some();
            let msg = if has_native {
                tr!("Restored original camera GPS coordinates")
            } else {
                tr!("Cleared GPS coordinates (no original camera GPS)")
            };
            apply_gps_to_files(
                &mut st,
                &app,
                &mut rt,
                &[file_idx],
                GpsEdit::None,
                true,
                Some(msg),
            );
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_pin_remove_gps(move |row| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(file_idx) = st.cells.get(cell_idx).map(|c| c.file) else {
                return;
            };
            apply_gps_to_files(
                &mut st,
                &app,
                &mut rt,
                &[file_idx],
                GpsEdit::Removed,
                true,
                None,
            );
        });
    }

    // 10. Empty map right-click context menu ("Place N photo(s) here" / "Reposition N photo(s) here")
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_context_menu(move |mx, my| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let st = state.borrow();
            let mut rt = rt.borrow_mut();

            let target_files: Vec<usize> = if !rt.dock_selected.is_empty() {
                st.files
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| rt.dock_selected.contains(*p))
                    .map(|(i, _)| i)
                    .collect()
            } else {
                let sel = selected_path_set(&st, &rt);
                st.files
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| sel.contains(*p))
                    .map(|(i, _)| i)
                    .collect()
            };

            if target_files.is_empty() {
                return;
            }

            let (lat, lon) = screen_to_lat_lon(
                f64::from(mx),
                f64::from(my),
                rt.center_lat,
                rt.center_lon,
                rt.zoom,
                rt.viewport_w,
                rt.viewport_h,
            );

            let any_geotagged = target_files
                .iter()
                .any(|&fi| effective_gps(&st, fi, &rt.gps_cache).0.is_some());
            let count = target_files.len();
            let action_label = if any_geotagged {
                if count == 1 {
                    tr!("Reposition 1 photo here")
                } else {
                    tr!("Reposition {} photos here", count)
                }
            } else if count == 1 {
                tr!("Place 1 photo here")
            } else {
                tr!("Place {} photos here", count)
            };

            rt.map_menu_lat = lat;
            rt.map_menu_lon = lon;
            rt.map_menu_rows = target_files;

            app.set_map_pin_menu_open(false);
            app.set_map_menu_x(mx);
            app.set_map_menu_y(my);
            app.set_map_menu_coords(SharedString::from(format_coords(lat, lon)));
            app.set_map_menu_action_label(SharedString::from(action_label));
            app.set_map_menu_open(true);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_context_apply(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            app.set_map_menu_open(false);
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let files = std::mem::take(&mut rt.map_menu_rows);
            let (lat, lon) = (rt.map_menu_lat, rt.map_menu_lon);
            if let Some(coord) = GpsCoord::from_degrees(lat, lon) {
                apply_gps_to_files(
                    &mut st,
                    &app,
                    &mut rt,
                    &files,
                    GpsEdit::Set(coord),
                    true,
                    None,
                );
            }
        });
    }

    {
        let app_weak = app.as_weak();
        app.on_map_dismiss_menus(move || {
            if let Some(app) = app_weak.upgrade() {
                app.set_map_menu_open(false);
                app.set_map_pin_menu_open(false);
            }
        });
    }

    // 11. Unlocated Dock selection, Select All, and Drag-to-Map Drop
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_dock_clicked(move |row, ctrl, shift| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(clicked_path) = st
                .cells
                .get(cell_idx)
                .and_then(|c| st.files.get(c.file))
                .cloned()
            else {
                return;
            };

            let unlocated_paths: Vec<PathBuf> = rt
                .unlocated_rows
                .iter()
                .filter_map(|&r| st.views.shown.get(r))
                .filter_map(|&c| st.cells.get(c))
                .filter_map(|cell| st.files.get(cell.file))
                .cloned()
                .collect();

            if shift {
                let anchor = rt
                    .dock_anchor
                    .clone()
                    .filter(|a| unlocated_paths.contains(a))
                    .unwrap_or_else(|| clicked_path.clone());
                if let (Some(a_idx), Some(c_idx)) = (
                    unlocated_paths.iter().position(|p| p == &anchor),
                    unlocated_paths.iter().position(|p| p == &clicked_path),
                ) {
                    let (start, end) = (a_idx.min(c_idx), a_idx.max(c_idx));
                    if !ctrl {
                        rt.dock_selected.clear();
                    }
                    for p in &unlocated_paths[start..=end] {
                        rt.dock_selected.insert(p.clone());
                    }
                    rt.dock_anchor = Some(anchor);
                }
            } else if ctrl {
                rt.dock_anchor = Some(clicked_path.clone());
                if !rt.dock_selected.remove(&clicked_path) {
                    rt.dock_selected.insert(clicked_path);
                }
            } else {
                rt.dock_anchor = Some(clicked_path.clone());
                rt.dock_selected.clear();
                rt.dock_selected.insert(clicked_path);
            }

            refresh_all(&mut st, &app, &mut rt, false);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_dock_select_all_toggle(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let all_paths: Vec<PathBuf> = rt
                .unlocated_rows
                .iter()
                .filter_map(|&r| st.views.shown.get(r))
                .filter_map(|&c| st.cells.get(c))
                .filter_map(|cell| st.files.get(cell.file))
                .cloned()
                .collect();

            if !all_paths.is_empty() && rt.dock_selected.len() == all_paths.len() {
                rt.dock_selected.clear();
                rt.dock_anchor = None;
            } else {
                rt.dock_anchor = all_paths.first().cloned();
                rt.dock_selected = all_paths.into_iter().collect();
            }
            refresh_all(&mut st, &app, &mut rt, false);
        });
    }

    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_dock_dropped(move |row, map_x, map_y| {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            let Some(row_u) = usize::try_from(row).ok() else {
                return;
            };
            let Some(&cell_idx) = st.views.shown.get(row_u) else {
                return;
            };
            let Some(file_idx) = st.cells.get(cell_idx).map(|c| c.file) else {
                return;
            };

            let (lat, lon) = screen_to_lat_lon(
                f64::from(map_x),
                f64::from(map_y),
                rt.center_lat,
                rt.center_lon,
                rt.zoom,
                rt.viewport_w,
                rt.viewport_h,
            );
            let Some(coord) = GpsCoord::from_degrees(lat, lon) else {
                return;
            };

            let dragged_path = &st.files[file_idx];
            let target_files: Vec<usize> =
                if rt.dock_selected.contains(dragged_path) && rt.dock_selected.len() > 1 {
                    st.files
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| rt.dock_selected.contains(*p))
                        .map(|(i, _)| i)
                        .collect()
                } else {
                    vec![file_idx]
                };

            // Keep the map viewport stationary where the user dropped the photo
            // (also prevent initial auto-fit from jumping on the very first drop).
            rt.has_initial_fit = true;

            apply_gps_to_files(
                &mut st,
                &app,
                &mut rt,
                &target_files,
                GpsEdit::Set(coord),
                true,
                None,
            );
        });
    }

    // 12. Escape key in Map View
    {
        let (state, rt, app_weak) = (state.clone(), rt.clone(), app.as_weak());
        app.on_map_escape(move || {
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if app.get_map_menu_open() || app.get_map_pin_menu_open() {
                app.set_map_menu_open(false);
                app.set_map_pin_menu_open(false);
                return;
            }
            let mut st = state.borrow_mut();
            let mut rt = rt.borrow_mut();
            if rt.repositioning_row.is_some() {
                rt.repositioning_row = None;
                app.set_map_repositioning(false);
                app.set_map_repositioning_name(SharedString::new());
                return;
            }
            if !rt.dock_selected.is_empty() {
                rt.dock_selected.clear();
                rt.dock_anchor = None;
                refresh_all(&mut st, &app, &mut rt, false);
                return;
            }
            app.set_map_open(false);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_unlocated_photo_from_strip_onto_map_geotags_it() {
        crate::testing::backend();
        let app = App::new().expect("App::new");
        app.window()
            .set_size(slint::LogicalSize::new(1200.0, 800.0));

        let files = vec![PathBuf::from("/tmp/greycard-test-unlocated.arw")];
        let mut st = State::empty(files, &app);
        st.views.shown = vec![0];
        st.window.write_sidecars = false;
        let state = Rc::new(Shared::new(st));
        let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
        install(&app, &state, &worker);

        app.set_left_hidden(true);
        app.set_grid_open(true);
        app.set_map_open(true);
        app.invoke_map_opened();

        // Trigger initial layout so map-area and strip-scroll have geometry.
        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(1200.0, 800.0),
            });
        assert_eq!(app.get_map_unlocated_count(), 1);
        assert_eq!(app.get_map_geotagged_count(), 0);

        // Strip is at the bottom (height ~190px -> y from 610 to 800, header 32px -> cards at y ~650..790).
        // Drag the first unlocated card upward and diagonally into the map (y = 300).
        crate::testing::drag(
            &app,
            &[(60.0, 720.0), (80.0, 680.0), (200.0, 500.0), (450.0, 300.0)],
        );

        assert_eq!(
            app.get_map_geotagged_count(),
            1,
            "photo dragged from bottom strip onto map must become geotagged"
        );
        assert_eq!(app.get_map_unlocated_count(), 0);
    }

    #[test]
    fn dragging_from_large_virtualized_strip_with_sidebar_open() {
        crate::testing::backend();
        let app = App::new().expect("App::new");
        app.window()
            .set_size(slint::LogicalSize::new(1400.0, 800.0));

        let files: Vec<PathBuf> = (0..100)
            .map(|i| PathBuf::from(format!("/tmp/greycard-test-unlocated-{i:03}.arw")))
            .collect();
        let mut st = State::empty(files, &app);
        st.views.shown = (0..100).collect();
        st.window.write_sidecars = false;
        let state = Rc::new(Shared::new(st));
        let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
        install(&app, &state, &worker);

        app.set_left_hidden(false);
        app.set_grid_open(true);
        app.set_map_open(true);
        app.invoke_map_opened();

        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(1400.0, 800.0),
            });
        assert_eq!(app.get_map_unlocated_count(), 100);
        assert_eq!(app.get_map_geotagged_count(), 0);

        // Left sidebar is ~240-260px wide, so map starts around x=260.
        // Start on a card in the bottom strip at x=340, y=720, pan slightly right first,
        // then drag up onto the map at x=650, y=300.
        crate::testing::drag(
            &app,
            &[
                (340.0, 720.0),
                (390.0, 720.0),
                (450.0, 560.0),
                (650.0, 300.0),
            ],
        );

        assert_eq!(
            app.get_map_geotagged_count(),
            1,
            "photo dragged from virtualized 100-photo strip with sidebar open must geotag"
        );
        assert_eq!(app.get_map_unlocated_count(), 99);
    }

    #[test]
    fn geotagging_new_photo_and_unloaded_sidecar_persists_to_disk() {
        crate::testing::backend();
        let dir = std::env::temp_dir().join(format!("greycard-map-gcd-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let new_raw = dir.join("brand_new.arw");
        let existing_raw = dir.join("existing_edit.arw");
        std::fs::write(&new_raw, b"dummy").expect("write new raw");
        std::fs::write(&existing_raw, b"dummy").expect("write existing raw");

        // Pre-create a .gcd on disk for `existing_raw` (with rating = 4, no GPS).
        let mut on_disk = greycard_edit::Sidecar::default();
        on_disk.meta.set_rating(4);
        on_disk
            .save_unchecked(&existing_raw, greycard_edit::Placement::Beside)
            .expect("write existing .gcd");

        let app = App::new().expect("App::new");
        app.window()
            .set_size(slint::LogicalSize::new(1200.0, 800.0));

        let files = vec![new_raw.clone(), existing_raw.clone()];
        let mut st = State::empty(files, &app);
        st.views.shown = vec![0, 1];
        st.window.write_sidecars = true;
        st.window.placement = greycard_edit::Placement::Beside;
        // Simulate library index rows whose sidecars have NOT been loaded from disk yet.
        for r in &mut st.from_row {
            r.read = false;
        }
        let state = Rc::new(Shared::new(st));
        let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
        install(&app, &state, &worker);

        app.set_left_hidden(true);
        app.set_grid_open(true);
        app.set_map_open(true);
        app.invoke_map_opened();
        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(1200.0, 800.0),
            });

        assert_eq!(app.get_map_unlocated_count(), 2);
        assert_eq!(app.get_map_geotagged_count(), 0);

        // Drag first card (brand_new.arw, no .gcd yet) onto map.
        crate::testing::drag(&app, &[(60.0, 720.0), (150.0, 500.0), (400.0, 300.0)]);
        assert_eq!(app.get_map_geotagged_count(), 1);
        assert_eq!(app.get_map_unlocated_count(), 1);

        // Drag remaining card (existing_edit.arw, unloaded .gcd on disk) onto map.
        crate::testing::drag(&app, &[(60.0, 720.0), (200.0, 500.0), (500.0, 320.0)]);
        assert_eq!(app.get_map_geotagged_count(), 2);
        assert_eq!(app.get_map_unlocated_count(), 0);

        // Verify both .gcd files on disk carry GPS and existing_edit kept its rating.
        let loaded_new = greycard_edit::Sidecar::load_as_file(&new_raw)
            .expect("load new .gcd")
            .expect("new .gcd must exist on disk");
        assert!(matches!(loaded_new.meta.gps, GpsEdit::Set(_)));

        let loaded_existing = greycard_edit::Sidecar::load_as_file(&existing_raw)
            .expect("load existing .gcd")
            .expect("existing .gcd must exist on disk");
        assert!(matches!(loaded_existing.meta.gps, GpsEdit::Set(_)));
        assert_eq!(loaded_existing.meta.rating, 4);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dragging_map_pin_onto_unlocated_strip_removes_gps() {
        crate::testing::backend();
        let app = App::new().expect("App::new");
        app.window()
            .set_size(slint::LogicalSize::new(1200.0, 800.0));

        let files = vec![PathBuf::from("/tmp/greycard-test-pin-to-strip.arw")];
        let mut st = State::empty(files, &app);
        st.views.shown = vec![0];
        st.window.write_sidecars = false;
        st.sidecars[0].meta.gps = GpsEdit::Set(GpsCoord::from_degrees(45.4642, 9.1914).unwrap());
        let state = Rc::new(Shared::new(st));
        let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
        install(&app, &state, &worker);

        app.set_left_hidden(true);
        app.set_grid_open(true);
        app.set_map_open(true);
        app.invoke_map_opened();
        app.window()
            .dispatch_event(slint::platform::WindowEvent::Resized {
                size: slint::LogicalSize::new(1200.0, 800.0),
            });

        assert_eq!(app.get_map_geotagged_count(), 1);
        assert_eq!(app.get_map_unlocated_count(), 0);

        // Pin is centered in map-area (width 1200, height 610 -> tip at (600, 305),
        // card occupies y = 177..293). Drag from card center down into the bottom strip (y = 720).
        crate::testing::drag(&app, &[(600.0, 240.0), (600.0, 480.0), (600.0, 720.0)]);

        assert_eq!(
            app.get_map_geotagged_count(),
            0,
            "pin dragged onto Unlocated strip must have its GPS removed"
        );
        assert_eq!(app.get_map_unlocated_count(), 1);
    }

    #[test]
    fn reopening_map_reads_saved_gcd_gps_for_unloaded_rows() {
        crate::testing::backend();
        let dir = std::env::temp_dir().join(format!("greycard-map-reopen-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        let raw = dir.join("saved_pos.arw");
        std::fs::write(&raw, b"dummy").expect("write raw");
        let saved_coord = GpsCoord::from_degrees(45.4642, 9.1914).unwrap();
        let mut sc = greycard_edit::Sidecar::default();
        sc.meta.gps = GpsEdit::Set(saved_coord);
        sc.save_unchecked(&raw, greycard_edit::Placement::Beside)
            .expect("write .gcd");

        // Fresh cache & State simulating a cold restart with unloaded library rows.
        let cache = NativeGpsCache::load();
        let (tx, rx) = std::sync::mpsc::channel();
        cache.probe_sidecar_gps(
            vec![raw.clone()],
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        rx.recv_timeout(Duration::from_secs(5))
            .expect("sidecar probe must notify");

        let app = App::new().expect("App::new");
        let mut st = State::empty(vec![raw.clone()], &app);
        st.from_row[0].read = false;
        let (coord, _, is_mod) = effective_gps(&st, 0, &cache);
        assert_eq!(coord, Some(saved_coord));
        assert!(is_mod);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persists_zoom_and_centers_on_selected_photo_across_restart() {
        crate::testing::backend();
        let dir =
            std::env::temp_dir().join(format!("greycard-map-zoom-focus-{}", std::process::id()));
        crate::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let settings_path = dir.join("settings.json");

        let milan = GpsCoord::from_degrees(45.4642, 9.1914).unwrap();
        let rome = GpsCoord::from_degrees(41.9028, 12.4964).unwrap();
        let files = vec![dir.join("milan.arw"), dir.join("rome.arw")];

        // Session 1: open map, change zoom to 12, verify it is persisted to settings.json.
        {
            let app = App::new().expect("App::new");
            let mut st = State::empty(files.clone(), &app);
            st.views.shown = vec![0, 1];
            st.current = Some(0);
            st.window.write_sidecars = false;
            st.window.settings_file = Some(settings_path.clone());
            st.sidecars[0].meta.gps = GpsEdit::Set(milan);
            st.sidecars[1].meta.gps = GpsEdit::Set(rome);
            let state = Rc::new(Shared::new(st));
            let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
            install(&app, &state, &worker);

            app.set_map_open(true);
            app.invoke_map_opened();
            // Step zoom down from initial 16 to 12.
            app.invoke_map_zoom_step(-4);

            let saved: settings::Settings =
                serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
            assert_eq!(saved.map_zoom, Some(12.0));
        }

        // Session 2: cold restart with the second photo (Rome) selected.
        {
            let app = App::new().expect("App::new");
            let mut st = State::empty(files.clone(), &app);
            st.views.shown = vec![0, 1];
            st.current = Some(1);
            st.window.write_sidecars = false;
            st.window.settings_file = Some(settings_path.clone());
            st.sidecars[0].meta.gps = GpsEdit::Set(milan);
            st.sidecars[1].meta.gps = GpsEdit::Set(rome);
            let state = Rc::new(Shared::new(st));
            let worker = Rc::new(crate::worker::Worker::headless(|_| {}));
            install(&app, &state, &worker);

            app.set_map_open(true);
            app.invoke_map_opened();

            let rt = MAP_RT.with(|c| c.borrow().clone()).unwrap();
            let rt = rt.borrow();
            assert!(
                (rt.zoom - 12.0).abs() < 1e-6,
                "expected restored zoom 12.0, got {}",
                rt.zoom
            );
            assert!(
                (rt.center_lat - rome.lat()).abs() < 1e-4
                    && (rt.center_lon - rome.lon()).abs() < 1e-4,
                "expected map centered on Rome ({}, {}), got ({}, {})",
                rome.lat(),
                rome.lon(),
                rt.center_lat,
                rt.center_lon
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
