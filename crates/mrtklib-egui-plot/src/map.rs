//! Web Mercator geometry and bounded, asynchronous tile loading.
#[path = "map_cache.rs"]
mod disk;
#[path = "map_policy.rs"]
mod policy;
use crate::navigation::{Bounds, Range};
use eframe::egui::{self, Color32, Shape, TextureHandle, TextureId};
use egui_plot::{PlotBounds, PlotGeometry, PlotItem, PlotItemBase, PlotPoint, PlotTransform};
use mrtklib_egui_plotkit::{ecef_to_enu, ecef_to_llh, enu_to_ecef, llh_to_ecef};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, mpsc},
    time::Duration,
};

const MAX_LAT: f64 = 85.0511287798066;
const MAX_ZOOM: u8 = 19;
const CACHE_SIZE: usize = 256;
const CONCURRENT: usize = 2;
const REQUEST_INTERVAL: Duration = Duration::from_millis(334);
const HISTORY_CAPACITY: usize = 8192;
// All tiles use the same subdivision so every shared edge has matching vertices.
const TILE_QUADS: usize = 4;
const TILE_SIDE: usize = TILE_QUADS + 1;
const USER_AGENT: &str = concat!("mrtklib-egui/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Tile {
    z: u8,
    x: u32,
    y: u32,
}
fn zoom(latitude: f64, metres_per_pixel: f64) -> u8 {
    let resolution =
        std::f64::consts::TAU * 6_378_137.0 * latitude.clamp(-MAX_LAT, MAX_LAT).to_radians().cos()
            / 256.0;
    (resolution / metres_per_pixel)
        .log2()
        .round()
        .clamp(0.0, f64::from(MAX_ZOOM)) as u8
}
/// Fractional XYZ coordinates; callers may pass +180 to obtain the east world edge.
fn xyz(latitude: f64, longitude: f64, z: u8) -> [f64; 2] {
    let n = f64::from(1_u32 << z);
    let lat = latitude.clamp(-MAX_LAT, MAX_LAT).to_radians();
    [
        (longitude + 180.0) / 360.0 * n,
        ((1.0 - lat.tan().asinh() / std::f64::consts::PI) / 2.0 * n).clamp(0.0, n),
    ]
}
fn latlon(x: f64, y: f64, z: u8) -> [f64; 2] {
    let n = f64::from(1_u32 << z);
    [
        (std::f64::consts::PI * (1.0 - 2.0 * y / n))
            .sinh()
            .atan()
            .to_degrees(),
        x / n * 360.0 - 180.0,
    ]
}
fn tile_position(tile: Tile, uv: [f64; 2], origin: [f64; 3], height: f64) -> [f64; 3] {
    // Canonicalize the dateline too: +180 and -180 must use identical arithmetic.
    let x = (f64::from(tile.x) + uv[0]).rem_euclid(f64::from(1_u32 << tile.z));
    let [lat, lon] = latlon(x, f64::from(tile.y) + uv[1], tile.z);
    ecef_to_enu(llh_to_ecef([lat, lon, height]), origin)
}
/// Bounds of all mesh vertices: curved edges can bulge beyond the corners.
fn tile_bounds(tile: Tile, origin: [f64; 3]) -> Bounds {
    let height = ecef_to_llh(origin)[2];
    let mut bounds = PlotBounds::NOTHING;
    for index in 0..TILE_SIDE * TILE_SIDE {
        let [e, n, _] = tile_position(tile, TileMesh::uv(index), origin, height);
        bounds.extend_with(&PlotPoint::new(e, n));
    }
    Bounds {
        x: Range::new(bounds.min()[0], bounds.max()[0]),
        y: Range::new(bounds.min()[1], bounds.max()[1]),
    }
}

/// Mercator UVs stay linear while the corresponding ENU grid follows convergence
/// and curvature. Transform f64 ENU positions only in the final plot drawing pass.
pub(crate) struct TileMesh {
    base: PlotItemBase,
    texture: TextureId,
    positions: [[f64; 3]; TILE_SIDE * TILE_SIDE],
}
impl TileMesh {
    fn new(tile: Tile, origin: [f64; 3], texture: TextureId) -> Self {
        let height = ecef_to_llh(origin)[2];
        Self {
            base: PlotItemBase::new(format!("tile {tile:?}")),
            texture,
            positions: std::array::from_fn(|i| tile_position(tile, Self::uv(i), origin, height)),
        }
    }
    fn uv(index: usize) -> [f64; 2] {
        [
            (index % TILE_SIDE) as f64 / TILE_QUADS as f64,
            (index / TILE_SIDE) as f64 / TILE_QUADS as f64,
        ]
    }
}
impl PlotItem for TileMesh {
    fn shapes(&self, _ui: &egui::Ui, transform: &PlotTransform, shapes: &mut Vec<Shape>) {
        let mut mesh = egui::epaint::Mesh::with_texture(self.texture);
        for (i, &[e, n, _]) in self.positions.iter().enumerate() {
            let [u, v] = Self::uv(i);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: transform.position_from_point(&PlotPoint::new(e, n)),
                uv: egui::pos2(u as f32, v as f32),
                color: Color32::WHITE,
            });
        }
        for row in 0..TILE_QUADS {
            for col in 0..TILE_QUADS {
                let nw = (row * TILE_SIDE + col) as u32;
                let sw = nw + TILE_SIDE as u32;
                mesh.add_triangle(nw, nw + 1, sw);
                mesh.add_triangle(nw + 1, sw + 1, sw);
            }
        }
        shapes.push(Shape::mesh(mesh));
    }
    fn initialize(&mut self, _range: std::ops::RangeInclusive<f64>) {}
    fn color(&self) -> Color32 {
        Color32::WHITE
    }
    fn geometry(&self) -> PlotGeometry<'_> {
        PlotGeometry::None
    }
    fn bounds(&self) -> PlotBounds {
        let mut bounds = PlotBounds::NOTHING;
        for &[e, n, _] in &self.positions {
            bounds.extend_with(&PlotPoint::new(e, n));
        }
        bounds
    }
    fn base(&self) -> &PlotItemBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut PlotItemBase {
        &mut self.base
    }
    fn allow_hover(&self) -> bool {
        false
    }
}
fn intersects(a: Bounds, b: Bounds) -> bool {
    a.x.min <= b.x.max && a.x.max >= b.x.min && a.y.min <= b.y.max && a.y.max >= b.y.min
}
/// Invert the local viewport at its corners/edge centres. Unwrap longitude around
/// the origin, then filter candidates against the four-corner quad bounds.
fn visible_tiles(origin: [f64; 3], bounds: Bounds, z: u8) -> Result<Vec<Tile>, String> {
    let origin_lon = ecef_to_llh(origin)[1];
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for e in [bounds.x.min, bounds.x.center(), bounds.x.max] {
        for n in [bounds.y.min, bounds.y.center(), bounds.y.max] {
            let [lat, lon, _] = ecef_to_llh(enu_to_ecef([e, n, 0.0], origin));
            let lon = origin_lon + (lon - origin_lon + 180.0).rem_euclid(360.0) - 180.0;
            let xy = xyz(lat, lon, z);
            for i in 0..2 {
                min[i] = min[i].min(xy[i]);
                max[i] = max[i].max(xy[i]);
            }
        }
    }
    let world = 1_i64 << z;
    // One candidate tile of margin covers the local projection approximation.
    let x0 = min[0].floor() as i64 - 1;
    let x1 = max[0].floor() as i64 + 1;
    let y0 = (min[1].floor() as i64 - 1).clamp(0, world - 1);
    let y1 = (max[1].floor() as i64 + 1).clamp(0, world - 1);
    if (x1 - x0 + 1) * (y1 - y0 + 1) > 4096 {
        return Err("Map extent exceeds the local tile projection; zoom in near the origin".into());
    }
    let mut tiles = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let tile = Tile {
                z,
                x: x.rem_euclid(world) as u32,
                y: y as u32,
            };
            if !tiles.contains(&tile) && intersects(tile_bounds(tile, origin), bounds) {
                tiles.push(tile);
            }
        }
    }
    Ok(tiles)
}

/// Keep the complete visible working set resident, including on large displays.
fn working_tiles_at(
    origin: [f64; 3],
    bounds: Bounds,
    pixels: f64,
    zooms: (u8, u8),
) -> Result<Vec<Tile>, String> {
    let mut z =
        zoom(ecef_to_llh(origin)[0], bounds.x.span() / pixels.max(1.0)).clamp(zooms.0, zooms.1);
    loop {
        let tiles = visible_tiles(origin, bounds, z)?;
        if tiles.len() <= CACHE_SIZE {
            return Ok(tiles);
        }
        // Zoom zero has only one distinct tile, so this always terminates.
        if z == zooms.0 {
            return Err(
                "Map visible set exceeds texture capacity at the provider minimum zoom; zoom in"
                    .into(),
            );
        }
        z -= 1;
    }
}

#[cfg(test)]
fn working_tiles(origin: [f64; 3], bounds: Bounds, pixels: f64) -> Result<Vec<Tile>, String> {
    working_tiles_at(origin, bounds, pixels, (0, 18))
}

struct TileImage {
    image: egui::ColorImage,
    stored: Option<Arc<disk::Stored>>,
    fetched: bool,
}
struct Arrival {
    generation: u64,
    tile: Tile,
    result: Result<Option<TileImage>, String>,
    complete: bool,
}
#[derive(Default)]
struct Counts {
    ok: u64,
    unchanged: u64,
    missing: u64,
    errors: u64,
}
struct Traffic {
    generation: u64,
    visible: Option<HashSet<Tile>>,
    providers: std::collections::BTreeMap<String, (std::time::Instant, Counts)>,
    history: std::collections::HashMap<(String, Tile), Validation>,
    history_limit: usize,
    in_flight: std::collections::HashMap<(String, Tile), u64>,
    clear_epoch: u64,
    #[cfg(test)]
    admissions: Vec<(Tile, Option<HashSet<Tile>>)>,
}
impl Default for Traffic {
    fn default() -> Self {
        Self {
            generation: 0,
            visible: None,
            providers: Default::default(),
            history: Default::default(),
            history_limit: HISTORY_CAPACITY,
            in_flight: Default::default(),
            clear_epoch: 0,
            #[cfg(test)]
            admissions: Vec::new(),
        }
    }
}
struct Validation {
    time: std::time::SystemTime,
    interval: Duration,
}
impl Validation {
    fn active(&self, now: std::time::SystemTime) -> bool {
        now.duration_since(self.time).unwrap_or_default() < self.interval
    }
}
/// The gate is independent of HTTP policy and disk state. Waiting work checks the
/// current visible set immediately before every request, including after a reset.
impl Traffic {
    fn allowed(&self, generation: u64, tile: Tile) -> bool {
        generation == self.generation && self.visible.as_ref().is_none_or(|v| v.contains(&tile))
    }
    fn remember(&mut self, key: (String, Tile), validation: Validation) {
        if self
            .history
            .get(&key)
            .is_some_and(|old| old.time > validation.time)
        {
            return;
        }
        if !self.history.contains_key(&key) && self.history.len() >= self.history_limit {
            let oldest = self
                .history
                .iter()
                .min_by_key(|(_, entry)| entry.time)
                .map(|(key, _)| key.clone())
                .expect("history capacity is positive");
            self.history.remove(&oldest);
        }
        self.history.insert(key, validation);
    }
}
type SharedDisk = Arc<std::sync::Mutex<disk::Disk>>;
fn cache_failure(error: impl std::fmt::Display, requires_disk: bool) -> String {
    let action = if requires_disk {
        "OpenStreetMap requests stopped"
    } else {
        "running without disk cache"
    };
    format!("Map cache: cannot read or write cache: {error}; {action}")
}
struct Maintenance {
    path: Result<std::path::PathBuf, String>,
    result: Result<Option<u64>, String>,
    clear: bool,
    touch: bool,
}
pub(crate) struct TileLayer {
    url: String,
    zooms: (u8, u8),
    pub drawn_zoom: Option<u8>,
    days: u32,
    disk_path: Result<Option<(std::path::PathBuf, u64)>, String>,
    disk: Option<SharedDisk>,
    requires_disk: bool,
    disk_error_reported: bool,
    disk_failed: bool,
    size: Option<u64>,
    maintenance_tx: mpsc::Sender<Maintenance>,
    maintenance_rx: mpsc::Receiver<Maintenance>,
    maintenance_pending: bool,
    touched: Option<std::time::Instant>,
    touch_pending: bool,
    traffic: Arc<std::sync::Mutex<Traffic>>,
    generation: u64,
    cache: VecDeque<(Tile, TextureHandle)>,
    policies: std::collections::HashMap<Tile, Arc<disk::Stored>>,
    fetched: HashSet<Tile>,
    loaded: HashSet<Tile>,
    #[cfg(test)]
    pub test_url: Option<String>,
    visible: Option<HashSet<Tile>>,
    failed: HashSet<Tile>,
    pending: HashSet<(u64, Tile)>,
    #[cfg(test)]
    worker_starts: usize,
    sender: mpsc::Sender<Arrival>,
    receiver: mpsc::Receiver<Arrival>,
    pub errors: Vec<String>,
}
impl Default for TileLayer {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        let (maintenance_tx, maintenance_rx) = mpsc::channel();
        Self {
            url: String::new(),
            zooms: (0, 18),
            drawn_zoom: None,
            days: 7,
            disk_path: Ok(None),
            disk: None,
            requires_disk: false,
            disk_error_reported: false,
            disk_failed: false,
            size: None,
            maintenance_tx,
            maintenance_rx,
            maintenance_pending: false,
            touched: None,
            touch_pending: false,
            traffic: Arc::new(std::sync::Mutex::new(Traffic::default())),
            generation: 0,
            cache: VecDeque::new(),
            policies: Default::default(),
            fetched: HashSet::new(),
            loaded: HashSet::new(),
            #[cfg(test)]
            test_url: None,
            visible: None,
            failed: HashSet::new(),
            pending: HashSet::new(),
            #[cfg(test)]
            worker_starts: 0,
            sender,
            receiver,
            errors: Vec::new(),
        }
    }
}
impl TileLayer {
    pub fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cache.clear();
        self.policies.clear();
        self.fetched.clear();
        self.loaded.clear();
        self.visible = None;
        self.drawn_zoom = None;
        self.failed.clear();
        self.touched = None;
        let mut traffic = self.traffic.lock().unwrap();
        traffic.generation = self.generation;
        traffic.visible = Some(HashSet::new());
        // Old workers remain owned and count against the concurrency cap.
    }
    pub fn pause(&mut self) {
        self.fetched.clear();
        self.cache.retain(|(tile, _)| {
            self.policies
                .get(tile)
                .is_none_or(|p| p.metadata.policy.is_storable())
        });
        self.policies.retain(|_, p| p.metadata.policy.is_storable());
        self.drawn_zoom = None;
        self.visible = Some(HashSet::new());
        self.traffic.lock().unwrap().visible = Some(HashSet::new());
    }
    #[cfg(test)]
    pub fn configure(&mut self, url: &str) {
        if self.url != url {
            self.url = url.to_owned();
            self.reset();
        }
        self.traffic.lock().unwrap().visible = None;
    }
    pub fn configure_options(
        &mut self,
        options: &crate::settings::Options,
        path: Result<std::path::PathBuf, String>,
    ) {
        self.requires_disk = options.tile_preset == crate::map_presets::Preset::OpenStreetMap;
        let disk_path = if options.disk_cache {
            path.map(|p| Some((p, u64::from(options.cache_size_mb) * 1_000_000)))
        } else {
            Ok(None)
        };
        if self.url != options.map_url()
            || self.zooms != options.tile_preset.zooms()
            || self.days != options.cache_fallback_days
            || self.disk_path != disk_path
        {
            if self.disk_path != disk_path {
                self.disk = disk_path
                    .as_ref()
                    .ok()
                    .and_then(|p| p.as_ref())
                    .map(|(p, cap)| {
                        Arc::new(std::sync::Mutex::new(disk::Disk::new(p.clone(), *cap)))
                    });
                self.disk_error_reported = false;
                self.disk_failed = false;
                self.size = None;
            }
            self.disk_path = disk_path;
            self.url = options.map_url().to_owned();
            self.zooms = options.tile_preset.zooms();
            self.days = options.cache_fallback_days;
            self.reset();
        }
    }
    pub fn disk_size_at(&self, path: &Result<std::path::PathBuf, String>) -> Option<u64> {
        if matches!((path, &self.disk_path), (Ok(path), Ok(Some((current, _)))) if path == current)
        {
            self.size
        } else {
            None
        }
    }
    #[cfg(test)]
    fn disk_size(&self) -> Option<u64> {
        self.size
    }
    pub fn clear_disk(&mut self, path: Result<std::path::PathBuf, String>, ctx: &egui::Context) {
        if self.maintenance_pending {
            return;
        }
        self.reset();
        self.traffic.lock().unwrap().clear_epoch += 1;
        let disk = match (&path, &self.disk_path) {
            (Ok(path), Ok(Some((current, _)))) if path == current => self.disk.clone(),
            _ => None,
        };
        let sender = self.maintenance_tx.clone();
        let notify = ctx.clone();
        let path_copy = path.clone();
        match std::thread::Builder::new()
            .name("plot-map-cache-clear".into())
            .spawn(move || {
                let result = path_copy.as_ref().map_err(Clone::clone).and_then(|p| {
                    let disk = disk.unwrap_or_else(|| {
                        Arc::new(std::sync::Mutex::new(disk::Disk::new(p.clone(), u64::MAX)))
                    });
                    let mut disk = disk.lock().unwrap();
                    disk.clear()
                        .map(|()| disk.size)
                        .map_err(|e| format!("Map cache: cannot clear cache: {}", e.kind()))
                });
                let _ = sender.send(Maintenance {
                    path: path_copy,
                    result,
                    clear: true,
                    touch: false,
                });
                notify.request_repaint();
            }) {
            Ok(_) => self.maintenance_pending = true,
            Err(e) => self.error(format!("Map cache: cannot start worker: {e}")),
        }
    }
    fn error(&mut self, error: String) {
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
    }
    pub fn status(&self) -> Vec<String> {
        self.traffic
            .lock()
            .unwrap()
            .providers
            .iter()
            .map(|(provider, (_, c))| {
                format!(
                    "Map {provider}: 200={} 304={} 404={} errors={}",
                    c.ok, c.unchanged, c.missing, c.errors
                )
            })
            .collect()
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.maintenance_rx.try_recv() {
            if done.clear {
                self.maintenance_pending = false;
            }
            if done.touch {
                self.touch_pending = false;
            }
            match done.result {
                Ok(size) => {
                    if matches!((&done.path, &self.disk_path), (Ok(path), Ok(Some((current, _)))) if path == current)
                    {
                        self.size = size;
                    }
                }
                Err(error) => {
                    if matches!((&done.path, &self.disk_path), (Ok(path), Ok(Some((current, _)))) if path == current)
                    {
                        self.disk_failed = true;
                    }
                    self.error(error);
                }
            }
        }
        // Disk workers publish only channel messages; the UI never takes their I/O lock.
        while let Ok(arrival) = self.receiver.try_recv() {
            if arrival.complete {
                self.pending.remove(&(arrival.generation, arrival.tile));
            }
            if arrival.generation != self.generation {
                continue;
            }
            if arrival.complete {
                self.loaded.insert(arrival.tile);
            }
            match arrival.result {
                Ok(Some(image)) => {
                    if self
                        .visible
                        .as_ref()
                        .is_some_and(|v| !v.contains(&arrival.tile))
                    {
                        continue;
                    }
                    let texture =
                        ctx.load_texture("map tile", image.image, egui::TextureOptions::LINEAR);
                    self.cache.retain(|(tile, _)| *tile != arrival.tile);
                    self.cache.push_back((arrival.tile, texture));
                    if image.fetched {
                        self.fetched.insert(arrival.tile);
                    }
                    if let Some(stored) = image.stored {
                        self.policies.insert(arrival.tile, stored);
                    }
                    if self.cache.len() > CACHE_SIZE {
                        let evict = self
                            .cache
                            .iter()
                            .position(|(tile, _)| {
                                self.visible.as_ref().is_none_or(|v| !v.contains(tile))
                            })
                            .expect("visible set fits texture cache");
                        let (tile, _) = self.cache.remove(evict).unwrap();
                        self.policies.remove(&tile);
                        self.fetched.remove(&tile);
                        self.loaded.remove(&tile);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.failed.insert(arrival.tile);
                    if error == "no tile" {
                        self.cache.retain(|(tile, _)| *tile != arrival.tile);
                        self.policies.remove(&arrival.tile);
                    } else {
                        self.error(format!("Map tiles: {error}"));
                    }
                }
            }
        }
    }
    fn request(&mut self, tile: Tile, ctx: &egui::Context) {
        if self.url.is_empty()
            || self.pending.len() >= CONCURRENT
            || self.maintenance_pending
            || self.failed.contains(&tile)
            || self.pending.contains(&(self.generation, tile))
        {
            return;
        }
        let url = self.request_url(tile);
        let now = std::time::SystemTime::now();
        {
            let traffic = self.traffic.lock().unwrap();
            let key = (self.url.clone(), tile);
            if traffic.in_flight.contains_key(&key) {
                return;
            }
            if (self.loaded.contains(&tile) || self.disk.is_none())
                && let Some(history) = traffic.history.get(&key)
                && history.active(now)
            {
                ctx.request_repaint_after(
                    history
                        .interval
                        .saturating_sub(now.duration_since(history.time).unwrap_or_default()),
                );
                return;
            }
        }
        if let Some(stored) = self.policies.get(&tile) {
            let metadata = &stored.metadata;
            let Ok(request) = policy::request(&url) else {
                return;
            };
            if metadata.fresh(&request, now) || !metadata.may_validate(&request, now, self.days) {
                return;
            }
        } else if self.cache.iter().any(|(t, _)| *t == tile) {
            return;
        }
        if let Err(error) = &self.disk_path
            && !self.disk_error_reported
        {
            self.disk_error_reported = true;
            self.error(cache_failure(error.clone(), self.requires_disk));
        }
        if self.requires_disk && (self.disk_failed || self.disk.is_none()) {
            return;
        }
        let job = Job {
            memory: self.policies.get(&tile).cloned(),
            template: self.url.clone(),
            url,
            tile,
            generation: self.generation,
            days: self.days,
            disk: self.disk.clone(),
            requires_disk: self.requires_disk,
            clear_epoch: self.traffic.lock().unwrap().clear_epoch,
            traffic: self.traffic.clone(),
            sender: self.sender.clone(),
            notify: ctx.clone(),
            maintenance: self.maintenance_tx.clone(),
            path: self
                .disk_path
                .as_ref()
                .ok()
                .and_then(|p| p.as_ref())
                .map(|(p, _)| p.clone()),
        };
        let sender = self.sender.clone();
        let generation = self.generation;
        let notify = ctx.clone();
        match std::thread::Builder::new()
            .name("plot-map-tile".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run()))
                    .unwrap_or_else(|_| Err("tile worker panicked".into()));
                {
                    let mut traffic = job.traffic.lock().unwrap();
                    let key = (job.template.clone(), tile);
                    if traffic.in_flight.get(&key) == Some(&generation) {
                        traffic.in_flight.remove(&key);
                    }
                }
                let _ = sender.send(Arrival {
                    generation,
                    tile,
                    result,
                    complete: true,
                });
                notify.request_repaint();
            }) {
            Ok(_) => {
                self.pending.insert((generation, tile));
                #[cfg(test)]
                {
                    self.worker_starts += 1;
                }
            }
            Err(e) => {
                self.failed.insert(tile);
                self.error(format!("Map tiles: cannot start worker: {e}"));
            }
        }
    }
    fn request_url(&self, tile: Tile) -> String {
        #[cfg(test)]
        if let Some(url) = &self.test_url {
            return tile_url(url, tile);
        }
        tile_url(&self.url, tile)
    }
    fn touch_disk(&mut self, tiles: &[Tile], ctx: &egui::Context) {
        if self.touch_pending
            || self
                .touched
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        let Some(disk) = self.disk.clone() else {
            return;
        };
        let template = self.url.clone();
        let path = self
            .disk_path
            .as_ref()
            .ok()
            .and_then(|p| p.as_ref())
            .map(|(p, _)| p.clone());
        let tiles = tiles.to_vec();
        let sender = self.maintenance_tx.clone();
        let ctx = ctx.clone();
        let traffic = self.traffic.clone();
        let generation = self.generation;
        let requires_disk = self.requires_disk;
        match std::thread::Builder::new()
            .name("plot-map-cache-touch".into())
            .spawn(move || {
                let active = traffic.lock().unwrap().generation == generation;
                let mut disk = disk.lock().unwrap();
                let result = if disk.disabled || !active {
                    Ok(disk.size)
                } else {
                    disk.touch(&template, &tiles, std::time::SystemTime::now())
                        .map(|()| disk.size)
                        .map_err(|e| {
                            disk.disabled = true;
                            cache_failure(e.kind(), requires_disk)
                        })
                };
                let _ = sender.send(Maintenance {
                    path: path.ok_or_else(|| "no cache path".into()),
                    result,
                    clear: false,
                    touch: true,
                });
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.touched = Some(std::time::Instant::now());
                self.touch_pending = true;
            }
            Err(error) => self.error(format!("Map cache: cannot start worker: {error}")),
        }
    }
    pub fn images(
        &mut self,
        ctx: &egui::Context,
        origin: [f64; 3],
        bounds: Bounds,
        pixels: f64,
    ) -> Vec<TileMesh> {
        self.drawn_zoom = None;
        let tiles = match working_tiles_at(origin, bounds, pixels, self.zooms) {
            Ok(tiles) => tiles,
            Err(error) => {
                self.error(error);
                self.pause();
                return vec![];
            }
        };
        self.visible = Some(tiles.iter().copied().collect());
        self.fetched
            .retain(|tile| self.visible.as_ref().unwrap().contains(tile));
        self.loaded.retain(|tile| {
            self.visible.as_ref().unwrap().contains(tile) || self.policies.contains_key(tile)
        });
        self.cache.retain(|(tile, _)| {
            self.visible.as_ref().unwrap().contains(tile)
                || self
                    .policies
                    .get(tile)
                    .is_none_or(|p| p.metadata.policy.is_storable())
        });
        self.policies.retain(|tile, p| {
            self.visible.as_ref().unwrap().contains(tile) || p.metadata.policy.is_storable()
        });
        self.traffic.lock().unwrap().visible = self.visible.clone();
        self.touch_disk(&tiles, ctx);
        let mut images = Vec::new();
        let now = std::time::SystemTime::now();
        for tile in tiles {
            if let Some(index) = self.cache.iter().position(|(t, _)| *t == tile) {
                let entry = self.cache.remove(index).unwrap();
                let usable = self.policies.get(&tile).is_none_or(|stored| {
                    let metadata = &stored.metadata;
                    let Ok(request) = policy::request(&self.request_url(tile)) else {
                        return false;
                    };
                    ctx.request_repaint_after(metadata.wake_after(&request, now, self.days));
                    metadata.usable(&request, now, self.days)
                });
                if usable || self.fetched.contains(&tile) {
                    self.drawn_zoom = Some(tile.z);
                    images.push(TileMesh::new(tile, origin, entry.1.id()));
                }
                self.cache.push_back(entry);
            }
            self.request(tile, ctx);
        }
        images
    }
}
fn tile_url(template: &str, tile: Tile) -> String {
    template
        .replace("{z}", &tile.z.to_string())
        .replace("{x}", &tile.x.to_string())
        .replace("{y}", &tile.y.to_string())
}

struct Job {
    memory: Option<Arc<disk::Stored>>,
    template: String,
    url: String,
    tile: Tile,
    generation: u64,
    days: u32,
    disk: Option<SharedDisk>,
    requires_disk: bool,
    clear_epoch: u64,
    traffic: Arc<std::sync::Mutex<Traffic>>,
    sender: mpsc::Sender<Arrival>,
    notify: egui::Context,
    maintenance: mpsc::Sender<Maintenance>,
    path: Option<std::path::PathBuf>,
}
impl Job {
    fn disk<T>(&self, operation: impl FnOnce(&mut disk::Disk) -> std::io::Result<T>) -> Option<T> {
        let shared = self.disk.as_ref()?;
        let mut disk = shared.lock().unwrap();
        if disk.disabled {
            return None;
        }
        match operation(&mut disk) {
            Ok(value) => {
                let _ = self.maintenance.send(Maintenance {
                    path: self.path.clone().ok_or_else(|| "no cache path".into()),
                    result: Ok(disk.size),
                    clear: false,
                    touch: false,
                });
                Some(value)
            }
            Err(error) => {
                disk.disabled = true;
                let _ = self.maintenance.send(Maintenance {
                    path: self.path.clone().ok_or_else(|| "no cache path".into()),
                    result: Err(cache_failure(error.kind(), self.requires_disk)),
                    clear: false,
                    touch: false,
                });
                None
            }
        }
    }
    fn image(&self, stored: &disk::Stored) -> Result<TileImage, String> {
        Ok(TileImage {
            image: decode(&stored.bytes)?,
            stored: Some(Arc::new(disk::Stored {
                bytes: stored.bytes.clone(),
                metadata: stored.metadata.clone(),
            })),
            fetched: false,
        })
    }
    fn admit(&self, provider: &str) -> bool {
        // Serial request starts at three per second, with no burst allowance.
        loop {
            if self.requires_disk
                && self
                    .disk
                    .as_ref()
                    .is_none_or(|d| d.lock().unwrap().disabled)
            {
                return false;
            }
            let delay = {
                let mut traffic = self.traffic.lock().unwrap();
                if !traffic.allowed(self.generation, self.tile) {
                    return false;
                }
                let wall = std::time::SystemTime::now();
                let key = (self.template.clone(), self.tile);
                if traffic
                    .history
                    .get(&key)
                    .is_some_and(|entry| entry.active(wall))
                    || traffic.in_flight.contains_key(&key)
                {
                    return false;
                }
                let now = std::time::Instant::now();
                let entry = traffic
                    .providers
                    .entry(provider.to_owned())
                    .or_insert((now, Counts::default()));
                if now >= entry.0 {
                    entry.0 = now + REQUEST_INTERVAL;
                    traffic.in_flight.insert(key, self.generation);
                    #[cfg(test)]
                    {
                        let visible = traffic.visible.clone();
                        traffic.admissions.push((self.tile, visible));
                    }
                    None
                } else {
                    Some(entry.0.duration_since(now))
                }
            };
            if let Some(delay) = delay {
                std::thread::sleep(delay);
            } else {
                break;
            }
        }
        true
    }
    fn run(&self) -> Result<Option<TileImage>, String> {
        let now = std::time::SystemTime::now();
        if self.requires_disk && self.disk(|d| d.verify_writable()).is_none() {
            return Ok(None);
        }
        let mut stored = self
            .memory
            .as_ref()
            .filter(|m| m.metadata.policy.is_storable())
            .map(|m| disk::Stored {
                bytes: m.bytes.clone(),
                metadata: m.metadata.clone(),
            })
            .or_else(|| {
                self.disk(|d| d.read(&self.template, self.tile, now))
                    .flatten()
            });
        let mut request = policy::request(&self.url)?;
        // Initializing/reading verifies that this directory can be used before
        // OSM reaches the network gate. A disabled cache is never an OSM fallback.
        if self.requires_disk
            && self
                .disk
                .as_ref()
                .is_none_or(|d| d.lock().unwrap().disabled)
        {
            return Ok(None);
        }
        if let Some(cached) = &mut stored {
            cached.metadata.refresh_fallback(&request, self.days);
            self.remember(&cached.metadata, &request);
        }
        if let Some(cached) = &stored {
            if cached.metadata.fresh(&request, now)
                || !cached.metadata.may_validate(&request, now, self.days)
            {
                return self.image(cached).map(Some);
            }
            if cached.metadata.usable(&request, now, self.days) {
                let _ = self.sender.send(Arrival {
                    generation: self.generation,
                    tile: self.tile,
                    result: self.image(cached).map(Some),
                    complete: false,
                });
                self.notify.request_repaint();
            }
            if let http_cache_semantics::BeforeRequest::Stale {
                request: conditional,
                ..
            } = cached.metadata.before_request(&request, now)
            {
                request = http::Request::from_parts(conditional, ());
            }
        }
        let provider = format!(
            "{}://{}:{}",
            request.uri().scheme_str().unwrap_or("http"),
            request.uri().host().unwrap_or("invalid provider"),
            request
                .uri()
                .port_u16()
                .unwrap_or(if request.uri().scheme_str() == Some("https") {
                    443
                } else {
                    80
                })
        );
        let response = match fetch_response(&request, || self.admit(&provider)) {
            Ok(Some(response)) => Ok(response),
            Ok(None) => return Ok(None),
            Err(error) => Err(error),
        };
        let status = response.as_ref().map(|r| r.response.status().as_u16());
        {
            let mut traffic = self.traffic.lock().unwrap();
            let counts = &mut traffic
                .providers
                .entry(provider)
                .or_insert((std::time::Instant::now(), Counts::default()))
                .1;
            match status {
                Ok(200) => counts.ok += 1,
                Ok(304) => counts.unchanged += 1,
                Ok(404) => counts.missing += 1,
                _ => counts.errors += 1,
            }
        }
        let Fetched {
            mut response,
            received: now,
            response_delay,
        } = response?;
        if response.status() == 404 {
            // A missing response invalidates any earlier cached representation.
            self.disk(|disk| disk.invalidate(&self.template, self.tile));
            return Err("no tile".into());
        }
        if response.status() == 304 {
            let Some(mut cached) = stored.take() else {
                return Err("unexpected HTTP status 304".into());
            };
            let (parts, _) = response.into_parts();
            cached.metadata = policy::revalidated(
                &cached.metadata,
                &request,
                &http::Response::from_parts(parts, ()),
                now,
                self.days,
                response_delay,
            )?;
            self.remember(&cached.metadata, &request);
            self.disk(|d| {
                if self.traffic.lock().unwrap().clear_epoch == self.clear_epoch {
                    d.update(&self.template, self.tile, &cached)
                } else {
                    Ok(())
                }
            });
            let mut image = self.image(&cached)?;
            image.fetched = true;
            return Ok(Some(image));
        }

        if response.status() != 200 {
            return Err(format!("HTTP status {}", response.status().as_u16()));
        }
        let metadata = policy::metadata(&request, &response, now, self.days, response_delay);
        let bytes = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()
            .map_err(fetch_error)?;
        let stored = disk::Stored { bytes, metadata };
        let mut image = self.image(&stored)?;
        image.fetched = true;
        self.remember(&stored.metadata, &request);
        self.disk(|d| {
            if self.traffic.lock().unwrap().clear_epoch == self.clear_epoch {
                d.write(&self.template, self.tile, &stored)
            } else {
                Ok(())
            }
        });
        Ok(Some(image))
    }
    fn remember(&self, metadata: &disk::Metadata, request: &http::Request<()>) {
        let validation = Validation {
            time: metadata.validated,
            interval: metadata.validation_interval(request, self.days),
        };
        self.traffic
            .lock()
            .unwrap()
            .remember((self.template.clone(), self.tile), validation);
    }
}
struct Fetched {
    response: http::Response<ureq::Body>,
    received: std::time::SystemTime,
    response_delay: Duration,
}
fn fetch_response(
    request: &http::Request<()>,
    before_send: impl FnOnce() -> bool,
) -> Result<Option<Fetched>, String> {
    let url = request.uri().to_string();
    let mut tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()));
    let roots = rustls_native_certs::load_native_certs();
    if roots.certs.is_empty() && url.starts_with("https://") {
        return Err("no native TLS roots available".into());
    }
    tls =
        tls.root_certs(ureq::tls::RootCerts::from(roots.certs.into_iter().map(
            |cert| ureq::tls::Certificate::from_der(cert.as_ref()).to_owned(),
        )));
    let agent = ureq::Agent::config_builder()
        .tls_config(tls.build())
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut get = agent.get(&url);
    for (name, value) in request.headers() {
        get = get.header(name, value);
    }
    if !before_send() {
        return Ok(None);
    }
    let sent = std::time::Instant::now();
    let response = get.call().map_err(fetch_error)?;
    Ok(Some(Fetched {
        response,
        received: std::time::SystemTime::now(),
        response_delay: sent.elapsed(),
    }))
}
#[cfg(test)]
fn fetch(url: &str) -> Result<egui::ColorImage, String> {
    let mut response = fetch_response(&policy::request(url)?, || true)?
        .unwrap()
        .response;
    if response.status() != 200 {
        return Err(format!("HTTP status {}", response.status().as_u16()));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(fetch_error)?;
    decode(&bytes)
}
fn decode(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "unknown tile image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .map_err(|e| match e {
            image::ImageError::Limits(_) => "tile image exceeds image limits".to_owned(),
            image::ImageError::Unsupported(_) => "unsupported tile image format".to_owned(),
            _ => "invalid tile image data".to_owned(),
        })?
        .to_rgba8();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

/// Keep diagnostics independent of tile coordinates and server credentials.
fn fetch_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(code) => format!("HTTP status {code}"),
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "invalid tile URL".into(),
        ureq::Error::Io(e) => format!("network I/O: {}", e.kind()),
        ureq::Error::LargeResponseHeader(_, _) => "HTTP response headers exceed limit".into(),
        ureq::Error::Protocol(_) => "HTTP protocol error".into(),
        ureq::Error::Timeout(_) => "request timed out".into(),
        ureq::Error::HostNotFound => "tile server hostname could not be resolved".into(),
        ureq::Error::RedirectFailed => "HTTP redirect failed".into(),
        ureq::Error::InvalidProxyUrl => "invalid proxy URL".into(),
        ureq::Error::ConnectionFailed => "connection failed".into(),
        ureq::Error::BodyExceedsLimit(_) => "HTTP response body exceeds limit".into(),
        ureq::Error::TooManyRedirects => "too many HTTP redirects".into(),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "TLS verification or protocol error".into(),
        ureq::Error::Pem(_) => "invalid TLS certificate format".into(),
        ureq::Error::RequireHttpsOnly(_) => "HTTPS required".into(),
        ureq::Error::ConnectProxyFailed(_) => "proxy CONNECT failed".into(),
        ureq::Error::TlsRequired => "TLS transport required".into(),
        ureq::Error::BodyStalled => "HTTP response body stalled".into(),
        // Error is non-exhaustive. Never format unknown variants or their payloads.
        _ => "network request failed".into(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::atomic::{AtomicUsize, Ordering},
    };

    pub(crate) struct Server {
        pub url: String,
        pub requests: Arc<AtomicUsize>,
        pub log: Arc<std::sync::Mutex<Vec<(std::time::Instant, String)>>>,
        stop: mpsc::Sender<()>,
        thread: Option<std::thread::JoinHandle<()>>,
    }
    impl Server {
        pub fn new() -> Self {
            Self::with_cache_headers("")
        }
        pub fn with_cache_headers(headers: &str) -> Self {
            Self::with_responses(headers, headers, Duration::ZERO)
        }
        fn with_responses(headers: &str, validation_headers: &str, delay: Duration) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!(
                "http://{}/{{z}}/{{x}}/{{y}}",
                listener.local_addr().unwrap()
            );
            let requests = Arc::new(AtomicUsize::new(0));
            let count = requests.clone();
            let log = Arc::new(std::sync::Mutex::new(Vec::new()));
            let request_log = log.clone();
            let (stop, receive) = mpsc::channel();
            let headers = headers.to_owned();
            let validation_headers = validation_headers.to_owned();
            let thread = std::thread::spawn(move || {
                let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
                let mut png = std::io::Cursor::new(Vec::new());
                image.write_to(&mut png, image::ImageFormat::Png).unwrap();
                while receive.try_recv().is_err() {
                    match listener.accept() {
                        Ok((mut socket, _)) => {
                            // Windows sockets inherit the listener's non-blocking mode.
                            socket.set_nonblocking(false).unwrap();
                            socket
                                .set_read_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            let mut request = Vec::new();
                            let mut byte = [0];
                            while !request.ends_with(b"\r\n\r\n") {
                                if socket.read(&mut byte).unwrap_or(0) == 0 {
                                    break;
                                }
                                request.push(byte[0]);
                            }
                            let request = String::from_utf8(request).unwrap();
                            assert!(
                                request
                                    .to_lowercase()
                                    .contains(&format!("user-agent: {USER_AGENT}"))
                            );
                            count.fetch_add(1, Ordering::SeqCst);
                            request_log
                                .lock()
                                .unwrap()
                                .push((std::time::Instant::now(), request.clone()));
                            if request.contains("/redirect/") {
                                // Invalid URI with a query credential that userinfo masking
                                // cannot remove from ureq-proto's BadLocationHeader payload.
                                write!(socket,
                                    "HTTP/1.1 302 Found\r\nLocation: http://{}/bad path?api_key=tile-secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                                    listener.local_addr().unwrap()).unwrap();
                                continue;
                            }
                            let (status, body) = if request.contains("/missing/") {
                                ("404 Not Found", &[][..])
                            } else if request.to_lowercase().contains("if-none-match: \"tile\"") {
                                assert!(request.to_lowercase().contains("if-modified-since:"));
                                ("304 Not Modified", &[][..])
                            } else if request.contains("/bad/") {
                                ("503 Service Unavailable", &[][..])
                            } else if request.contains("/invalid/") {
                                ("200 OK", &b"not a PNG"[..])
                            } else {
                                ("200 OK", png.get_ref().as_slice())
                            };
                            let headers = if status.starts_with("304") {
                                &validation_headers
                            } else {
                                &headers
                            };
                            std::thread::sleep(delay);
                            let header = format!(
                                "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            socket.write_all(header.as_bytes()).unwrap();
                            socket.write_all(body).unwrap();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2))
                        }
                        Err(e) => panic!("local server: {e}"),
                    }
                }
            });
            Self {
                url,
                requests,
                log,
                stop,
                thread: Some(thread),
            }
        }
    }
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.stop.send(());
            let result = self.thread.take().unwrap().join();
            // A second panic while a failing test unwinds would abort the whole test binary.
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
    pub fn wait(layer: &mut TileLayer, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !layer.pending.is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "tile worker did not finish"
            );
            layer.poll(ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn drawn_mesh(tile: &TileMesh, transform: &PlotTransform) -> egui::epaint::Mesh {
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            tile.shapes(ui, transform, &mut shapes);
        });
        output.textures_delta.clear();
        assert_eq!(shapes.len(), 1);
        let Shape::Mesh(mesh) = shapes.pop().unwrap() else {
            panic!("tile must draw a textured mesh");
        };
        assert!(mesh.is_valid());
        assert_eq!(mesh.texture_id, tile.texture);
        assert!(!tile.allow_hover());
        (*mesh).clone()
    }
    #[test]
    fn adjacent_meshes_share_exact_enu_and_screen_edges_far_from_origin_and_at_dateline() {
        for lon in [139.0, 179.99999] {
            let origin = llh_to_ecef([35.0, lon, 100.0]);
            for east in [0.0, 20_000.0] {
                let [lat, lon, _] = ecef_to_llh(enu_to_ecef([east, 0.0, 0.0], origin));
                for z in [8, 12, 18] {
                    let [x, y] = xyz(lat, lon, z);
                    let tile = Tile {
                        z,
                        x: x.floor() as u32,
                        y: y.floor() as u32,
                    };
                    let texture = TextureId::Managed(7);
                    let center = TileMesh::new(tile, origin, texture);
                    let right = TileMesh::new(
                        Tile {
                            x: (tile.x + 1) % (1 << z),
                            ..tile
                        },
                        origin,
                        texture,
                    );
                    let below = TileMesh::new(
                        Tile {
                            y: tile.y + 1,
                            ..tile
                        },
                        origin,
                        texture,
                    );
                    let transform = PlotTransform::new(
                        egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 600.0)),
                        center.bounds(),
                        [false, false],
                    );
                    let mesh = drawn_mesh(&center, &transform);
                    let right_mesh = drawn_mesh(&right, &transform);
                    let below_mesh = drawn_mesh(&below, &transform);
                    assert_eq!(mesh.vertices.len(), TILE_SIDE * TILE_SIDE);
                    assert_eq!(mesh.indices.len(), TILE_QUADS * TILE_QUADS * 6);
                    for i in 0..TILE_SIDE {
                        let east_edge = i * TILE_SIDE + TILE_QUADS;
                        let west_edge = i * TILE_SIDE;
                        let south_edge = TILE_QUADS * TILE_SIDE + i;
                        assert_eq!(center.positions[east_edge], right.positions[west_edge]);
                        assert_eq!(center.positions[south_edge], below.positions[i]);
                        assert_eq!(
                            mesh.vertices[east_edge].pos,
                            right_mesh.vertices[west_edge].pos
                        );
                        assert_eq!(mesh.vertices[south_edge].pos, below_mesh.vertices[i].pos);
                    }
                    for (i, vertex) in mesh.vertices.iter().enumerate() {
                        let [u, v] = TileMesh::uv(i);
                        assert_eq!(vertex.uv, egui::pos2(u as f32, v as f32));
                        let [e, n, _] = center.positions[i];
                        assert_eq!(
                            vertex.pos,
                            transform.position_from_point(&PlotPoint::new(e, n))
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn mesh_vertices_round_trip_to_mercator_corners_and_subdivision_coordinates() {
        let origin = llh_to_ecef([35.0, 139.0, 100.0]);
        let [lat, lon, _] = ecef_to_llh(enu_to_ecef([20_000.0, 0.0, 0.0], origin));
        for z in [8, 12, 18] {
            let [x, y] = xyz(lat, lon, z);
            let tile = Tile {
                z,
                x: x.floor() as u32,
                y: y.floor() as u32,
            };
            let mesh = TileMesh::new(tile, origin, TextureId::Managed(7));
            for (i, &position) in mesh.positions.iter().enumerate() {
                let [u, v] = TileMesh::uv(i);
                let [lat, lon, height] = ecef_to_llh(enu_to_ecef(position, origin));
                let [x, y] = xyz(lat, lon, z);
                assert!((x - f64::from(tile.x) - u).abs() < 1e-9);
                assert!((y - f64::from(tile.y) - v).abs() < 1e-9);
                assert!((height - 100.0).abs() < 1e-7);
            }
            // The curved edge's midpoint is projected, not interpolated in ENU.
            let mid = mesh.positions[TILE_QUADS / 2];
            let a = mesh.positions[0];
            let b = mesh.positions[TILE_QUADS];
            if z == 8 {
                assert!((mid[1] - (a[1] + b[1]) / 2.0).abs() > 1.0);
            }
        }
    }
    #[test]
    fn visible_tiles_include_converged_quad_corners_outside_the_old_diagonal_bounds() {
        let origin = llh_to_ecef([35.0, 139.0, 100.0]);
        let [lat, lon, _] = ecef_to_llh(enu_to_ecef([20_000.0, 0.0, 0.0], origin));
        let [x, y] = xyz(lat, lon, 12);
        let tile = Tile {
            z: 12,
            x: x.floor() as u32,
            y: y.floor() as u32,
        };
        let mesh = TileMesh::new(tile, origin, TextureId::Managed(7));
        let nw = mesh.positions[0];
        let ne = mesh.positions[TILE_QUADS];
        let se = mesh.positions[TILE_SIDE * TILE_SIDE - 1];
        let old = Bounds {
            x: Range::new(nw[0].min(se[0]), nw[0].max(se[0])),
            y: Range::new(nw[1].min(se[1]), nw[1].max(se[1])),
        };
        let view = Bounds {
            x: Range::new(ne[0] - 0.1, ne[0] + 0.1),
            y: Range::new(ne[1] - 0.1, ne[1] + 0.1),
        };
        assert!(!intersects(old, view));
        assert!(intersects(tile_bounds(tile, origin), view));
        assert!(visible_tiles(origin, view, tile.z).unwrap().contains(&tile));
    }
    #[test]
    fn mercator_zoom_indices_and_inverse() {
        let resolution = std::f64::consts::TAU * 6_378_137.0 / 256.0;
        assert_eq!(zoom(0.0, resolution), 0);
        assert_eq!(zoom(0.0, resolution / 1024.0), 10);
        assert_eq!(zoom(60.0, resolution / 1024.0), 9);
        assert_eq!(zoom(0.0, 1e-5), 19);
        assert_eq!(zoom(0.0, 1e9), 0);
        assert_eq!(xyz(0.0, 0.0, 3), [4.0, 4.0]);
        assert_eq!(xyz(90.0, -180.0, 3), [0.0, 0.0]);
        assert_eq!(xyz(-90.0, 180.0, 3), [8.0, 8.0]);
        for z in [0, 8, 18] {
            let [x, y] = xyz(35.0, 139.0, z);
            let [lat, lon] = latlon(x, y, z);
            assert!((lat - 35.0).abs() < 1e-10);
            assert!((lon - 139.0).abs() < 1e-10);
            let tile = Tile {
                z,
                x: x.floor() as u32,
                y: y.floor() as u32,
            };
            let nw = latlon(f64::from(tile.x), f64::from(tile.y), z);
            let se = latlon(f64::from(tile.x + 1), f64::from(tile.y + 1), z);
            assert!(nw[0] >= 35.0 && se[0] <= 35.0);
            assert!(nw[1] <= 139.0 && se[1] >= 139.0);
        }
    }
    #[test]
    fn corner_enu_and_visible_range_including_dateline() {
        for lon in [139.0, 179.99999, -179.99999] {
            let origin = llh_to_ecef([35.0, lon, 100.0]);
            let bounds = Bounds {
                x: Range::new(-200.0, 200.0),
                y: Range::new(-150.0, 150.0),
            };
            let tiles = visible_tiles(origin, bounds, 18).unwrap();
            assert!(!tiles.is_empty() && tiles.len() < 30, "{tiles:?}");
            assert!(
                tiles
                    .iter()
                    .all(|&t| intersects(tile_bounds(t, origin), bounds))
            );
            for tile in tiles {
                let b = tile_bounds(tile, origin);
                for dx in [0, 1] {
                    for dy in [0, 1] {
                        let [lat, lon] = latlon(f64::from(tile.x + dx), f64::from(tile.y + dy), 18);
                        let corner = ecef_to_enu(llh_to_ecef([lat, lon, 100.0]), origin);
                        assert!(corner[0] >= b.x.min - 1e-6 && corner[0] <= b.x.max + 1e-6);
                        assert!(corner[1] >= b.y.min - 1e-6 && corner[1] <= b.y.max + 1e-6);
                    }
                }
                assert!(b.x.span() > 100.0 && b.x.span() < 150.0);
            }
            // The complete nearby grid is an independent check for missed intersections.
            let [cx, cy] = xyz(35.0, lon, 18);
            for dx in -5..=5 {
                for dy in -5..=5 {
                    let tile = Tile {
                        z: 18,
                        x: ((cx.floor() as i64 + dx).rem_euclid(1 << 18)) as u32,
                        y: (cy.floor() as i64 + dy) as u32,
                    };
                    assert_eq!(
                        visible_tiles(origin, bounds, 18).unwrap().contains(&tile),
                        intersects(tile_bounds(tile, origin), bounds)
                    );
                }
            }
        }
    }
    #[test]
    fn worker_caches_png_suppresses_failures_and_deduplicates_errors() {
        let server = Server::new();
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure(&server.url);
        let tile = Tile { z: 18, x: 1, y: 1 };
        layer.request(tile, &ctx);
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        assert_eq!(layer.cache.len(), 1);
        assert_eq!(layer.cache[0].1.size(), [2, 2]);
        let origin = llh_to_ecef([35.0, 139.0, 0.0]);
        // Rendering a cached tile touches its LRU entry, without another request.
        let [x, y] = xyz(35.0, 139.0, 18);
        let tile = Tile {
            z: 18,
            x: x as u32,
            y: y as u32,
        };
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        let b = tile_bounds(tile, origin);
        let inside = Bounds {
            x: Range::new(b.x.center() - 1.0, b.x.center() + 1.0),
            y: Range::new(b.y.center() - 1.0, b.y.center() + 1.0),
        };
        assert_eq!(layer.images(&ctx, origin, inside, 100.0).len(), 1);
        assert_eq!(server.requests.load(Ordering::SeqCst), 2);
        layer.configure(&server.url.replace("/{z}", "/bad/{z}"));
        for x in 1..=2 {
            layer.request(Tile { x, ..tile }, &ctx);
        }
        wait(&mut layer, &ctx);
        assert_eq!(layer.errors, ["Map tiles: HTTP status 503"]);
        for _ in 0..5 {
            for x in 1..=2 {
                layer.request(Tile { x, ..tile }, &ctx);
            }
        }
        assert!(layer.pending.is_empty());
        assert_eq!(server.requests.load(Ordering::SeqCst), 4);
        layer.reset();
        layer.traffic.lock().unwrap().visible = None;
        layer.request(Tile { x: 1, ..tile }, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 5);
        assert_eq!(layer.errors.len(), 1);
        layer.configure(&server.url.replace("/{z}", "/invalid/{z}"));
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert!(layer.failed.contains(&tile));
        assert_eq!(layer.errors.len(), 2);
    }
    #[test]
    fn cache_is_bounded_and_failed_ids_survive_eviction() {
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        let failed = Tile {
            z: 10,
            x: 900,
            y: 1,
        };
        layer.failed.insert(failed);
        for x in 0..=CACHE_SIZE as u32 {
            layer
                .sender
                .send(Arrival {
                    generation: layer.generation,
                    tile: Tile { z: 10, x, y: 1 },
                    result: Ok(Some(TileImage {
                        image: egui::ColorImage::new([2, 2], vec![egui::Color32::WHITE; 4]),
                        stored: None,
                        fetched: false,
                    })),
                    complete: true,
                })
                .unwrap();
            layer.poll(&ctx);
        }
        assert_eq!(layer.cache.len(), CACHE_SIZE);
        assert_eq!(layer.cache.front().unwrap().0.x, 1);
        assert_eq!(layer.cache.back().unwrap().0.x, CACHE_SIZE as u32);
        assert!(layer.failed.contains(&failed));
    }
    #[test]
    fn stationary_4k_view_fits_cache_and_finishes_requesting() {
        let server = Server::new();
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure(&server.url);
        let origin = llh_to_ecef([35.0, 139.0, 0.0]);
        let resolution = std::f64::consts::TAU * 6_378_137.0 * 35.0_f64.to_radians().cos()
            / (256.0 * f64::from(1_u32 << 14));
        let half = resolution * 4096.0 / 2.0;
        let bounds = Bounds {
            x: Range::new(-half, half),
            y: Range::new(-half, half),
        };
        assert!(visible_tiles(origin, bounds, 14).unwrap().len() > CACHE_SIZE);
        let expected = working_tiles(origin, bounds, 4096.0).unwrap();
        assert!(!expected.is_empty() && expected.len() <= CACHE_SIZE);
        assert!(expected.iter().all(|tile| tile.z < 14));

        // A previous view has already filled the cache with unrelated tiles.
        for x in 0..CACHE_SIZE as u32 {
            layer
                .sender
                .send(Arrival {
                    generation: layer.generation,
                    tile: Tile { z: 18, x, y: 1 },
                    result: Ok(Some(TileImage {
                        image: egui::ColorImage::new([2, 2], vec![egui::Color32::WHITE; 4]),
                        stored: None,
                        fetched: false,
                    })),
                    complete: true,
                })
                .unwrap();
        }
        layer.poll(&ctx);
        for _ in 0..=CACHE_SIZE {
            let images = layer.images(&ctx, origin, bounds, 4096.0);
            if images.len() == expected.len() {
                break;
            }
            wait(&mut layer, &ctx);
        }
        assert_eq!(
            layer.images(&ctx, origin, bounds, 4096.0).len(),
            expected.len()
        );
        assert_eq!(layer.drawn_zoom, Some(expected[0].z));
        assert!(layer.errors.is_empty());
        assert!(layer.cache.len() <= CACHE_SIZE);
        assert_eq!(server.requests.load(Ordering::SeqCst), expected.len());
        for _ in 0..10 {
            assert_eq!(
                layer.images(&ctx, origin, bounds, 4096.0).len(),
                expected.len()
            );
            assert!(layer.pending.is_empty());
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), expected.len());
    }
    #[test]
    fn obsolete_arrivals_cannot_evict_the_visible_working_set() {
        let ctx = egui::Context::default();
        let mut layer = TileLayer {
            visible: Some(
                (0..CACHE_SIZE as u32)
                    .map(|x| Tile { z: 18, x, y: 1 })
                    .collect(),
            ),
            ..Default::default()
        };
        for x in 0..=CACHE_SIZE as u32 {
            layer
                .sender
                .send(Arrival {
                    generation: layer.generation,
                    tile: Tile { z: 18, x, y: 1 },
                    result: Ok(Some(TileImage {
                        image: egui::ColorImage::new([2, 2], vec![egui::Color32::WHITE; 4]),
                        stored: None,
                        fetched: false,
                    })),
                    complete: true,
                })
                .unwrap();
        }
        layer.poll(&ctx);
        assert_eq!(layer.cache.len(), CACHE_SIZE);
        assert_eq!(layer.cache.front().unwrap().0.x, 0);
        assert_eq!(layer.cache.back().unwrap().0.x, CACHE_SIZE as u32 - 1);
    }
    #[test]
    fn malformed_redirect_never_exposes_location_query_credentials() {
        let server = Server::new();
        let url = server.url.replace("/{z}/{x}/{y}", "/redirect/0/0/0");
        assert_eq!(fetch(&url).unwrap_err(), "HTTP status 302");
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn fetch_errors_never_format_untrusted_payloads() {
        const SECRET: &str = "http://localhost/?api_key=tile-secret";
        for (error, expected) in [
            (ureq::Error::BadUri(SECRET.into()), "invalid tile URL"),
            (
                ureq::Error::Io(std::io::Error::other(SECRET)),
                "network I/O: other error",
            ),
            (
                ureq::Error::Tls(SECRET),
                "TLS verification or protocol error",
            ),
            (
                ureq::Error::Rustls(rustls::Error::General(SECRET.into())),
                "TLS verification or protocol error",
            ),
            (
                ureq::Error::RequireHttpsOnly(SECRET.into()),
                "HTTPS required",
            ),
            (
                ureq::Error::ConnectProxyFailed(SECRET.into()),
                "proxy CONNECT failed",
            ),
            (
                ureq::Error::Other(Box::new(std::io::Error::other(SECRET))),
                "network request failed",
            ),
        ] {
            assert_eq!(fetch_error(error), expected);
        }
    }
    #[test]
    fn reset_retains_concurrency_ownership_and_discards_stale_results() {
        let server = Server::new();
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure(&server.url);
        for x in 0..3 {
            layer.request(Tile { z: 2, x, y: 1 }, &ctx);
        }
        assert_eq!(layer.pending.len(), 2);
        layer.reset();
        layer.request(Tile { z: 2, x: 3, y: 1 }, &ctx);
        assert_eq!(layer.pending.len(), 2);
        wait(&mut layer, &ctx);
        assert!(layer.cache.is_empty());
        assert!(server.requests.load(Ordering::SeqCst) <= CONCURRENT);
    }

    #[test]
    fn culling_bounds_contain_every_mesh_vertex() {
        // A northern origin at a tile's longitude midpoint: the southern edge bulges south.
        let z = 8;
        let tile = Tile { z, x: 200, y: 60 };
        let [lat, lon] = latlon(200.5, 60.0, z);
        let origin = llh_to_ecef([lat, lon, 0.0]);
        let b = tile_bounds(tile, origin);
        let height = ecef_to_llh(origin)[2];
        let corners_min_n = [[0.0, 1.0], [1.0, 1.0]]
            .map(|uv| tile_position(tile, uv, origin, height)[1])
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let edge_mid = tile_position(tile, [0.5, 1.0], origin, height)[1];
        assert!(edge_mid < corners_min_n, "{edge_mid} {corners_min_n}");
        for index in 0..TILE_SIDE * TILE_SIDE {
            let [e, n, _] = tile_position(tile, TileMesh::uv(index), origin, height);
            assert!(b.x.min <= e && e <= b.x.max && b.y.min <= n && n <= b.y.max);
        }
        let view = Bounds {
            x: Range::new(-1.0, 1.0),
            y: Range::new(edge_mid - 1.0, (edge_mid + corners_min_n) / 2.0),
        };
        assert!(intersects(b, view));
    }
    fn cache_options(server: &Server, directory: &std::path::Path) -> crate::settings::Options {
        crate::settings::Options {
            tile_preset: crate::map_presets::Preset::Custom,
            tile_url: server.url.clone(),
            cache_directory: directory.to_string_lossy().into_owned(),
            ..Default::default()
        }
    }
    fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "plot-map-worker-{}",
            mrtklib_egui_supervisor::generate_token()
        ))
    }
    #[test]
    fn jpeg_fixture_decodes_and_provider_zoom_clamps() {
        let rgb = image::RgbImage::from_pixel(2, 3, image::Rgb([40, 80, 120]));
        let mut jpeg = std::io::Cursor::new(Vec::new());
        rgb.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(decode(jpeg.get_ref()).unwrap().size, [2, 3]);
        let origin = llh_to_ecef([35.0, 139.0, 0.0]);
        for preset in crate::map_presets::Preset::ALL {
            let (min, max) = preset.zooms();
            let close = Bounds {
                x: Range::new(-0.01, 0.01),
                y: Range::new(-0.01, 0.01),
            };
            assert!(
                working_tiles_at(origin, close, 1000.0, (min, max))
                    .unwrap()
                    .iter()
                    .all(|t| t.z == max)
            );
            assert_eq!(zoom(35.0, 1e9).clamp(min, max), min);
        }
    }
    #[test]
    fn disk_readback_conditional_304_clear_and_missing_tile() {
        let server = Server::with_cache_headers(
            "Cache-Control: max-age=1, stale-while-revalidate=60\r\nETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
        );
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let tile = Tile { z: 18, x: 1, y: 1 };
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        assert!(!directory.exists());
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        assert!(directory.join("README.txt").exists());
        assert!(layer.disk_size().unwrap() > 0);
        layer.reset();
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            1,
            "fresh disk read must avoid HTTP"
        );
        std::thread::sleep(Duration::from_millis(1100));
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 2);
        assert!(layer.status()[0].contains("304=1"));
        assert!(layer.errors.is_empty(), "{:?}", layer.errors);
        layer.clear_disk(Ok(directory.clone()), &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while layer.maintenance_pending {
            assert!(std::time::Instant::now() < deadline);
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(layer.disk_size(), Some(0));
        let mut missing = options;
        missing.tile_url = server.url.replace("/{z}", "/missing/{z}");
        layer.configure_options(&missing, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert!(layer.failed.contains(&tile));
        assert!(layer.errors.is_empty());
        assert!(layer.status()[0].contains("404=1"));
        layer.request(tile, &ctx);
        assert!(layer.pending.is_empty());
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn fallback_setting_applies_to_existing_disk_entries() {
        let server = Server::with_cache_headers(
            "ETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
        );
        let directory = temp();
        let mut options = cache_options(&server, &directory);
        let mut layer = TileLayer::default();
        let ctx = egui::Context::default();
        let tile = Tile { z: 1, x: 1, y: 1 };
        for days in [7, 0, 7] {
            options.cache_fallback_days = days;
            layer.configure_options(&options, Ok(directory.clone()));
            layer.traffic.lock().unwrap().visible = None;
            layer.request(tile, &ctx);
            wait(&mut layer, &ctx);
            let metadata = &layer.policies[&tile].metadata;
            let request = policy::request(&tile_url(&server.url, tile)).unwrap();
            assert_eq!(metadata.fresh(&request, metadata.validated), days > 0);
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn expires_introduced_by_304_replaces_local_fallback() {
        let server = Server::with_responses(
            "ETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
            "ETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\nExpires: Wed, 01 Jan 2031 00:00:00 GMT\r\n",
            Duration::ZERO,
        );
        let directory = temp();
        let mut options = cache_options(&server, &directory);
        options.cache_fallback_days = 0;
        let mut layer = TileLayer::default();
        let ctx = egui::Context::default();
        let tile = Tile { z: 1, x: 1, y: 1 };
        layer.configure_options(&options, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        std::thread::sleep(Duration::from_millis(1050));
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        let metadata = &layer.policies[&tile].metadata;
        let request = policy::request(&tile_url(&server.url, tile)).unwrap();
        assert!(metadata.fresh(&request, std::time::SystemTime::now()));
        assert!(
            !metadata
                .headers
                .iter()
                .any(|(key, _)| key == "cache-control"),
            "synthetic max-age must not shadow new Expires"
        );
        assert!(layer.status()[0].contains("304=1"));
        assert!(layer.errors.is_empty(), "{:?}", layer.errors);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn response_delay_counts_towards_age_against_localhost() {
        let server = Server::with_responses(
            "Cache-Control: max-age=2\r\nAge: 1\r\n",
            "",
            Duration::from_millis(1200),
        );
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        let tile = Tile { z: 1, x: 1, y: 1 };
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        let metadata = &layer.policies[&tile].metadata;
        let request = policy::request(&tile_url(&server.url, tile)).unwrap();
        assert!(metadata.response_delay >= Duration::from_millis(1200));
        // Age=1 alone is fresh under max-age=2; transit makes it stale on arrival.
        assert!(
            metadata
                .policy
                .before_request(&request, metadata.validated)
                .satisfies_without_revalidation()
        );
        assert!(!metadata.fresh(&request, metadata.validated));
        assert!(matches!(
            metadata.before_request(&request, metadata.validated),
            http_cache_semantics::BeforeRequest::Stale { .. }
        ));
        let mut disk = disk::Disk::new(directory.clone(), u64::MAX);
        let persisted = disk
            .read(&server.url, tile, metadata.validated)
            .unwrap()
            .unwrap();
        assert_eq!(persisted.metadata.response_delay, metadata.response_delay);
        assert!(!persisted.metadata.fresh(&request, metadata.validated));
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn new_304_headers_update_policy_and_sidecar_without_losing_body() {
        let server = Server::with_responses(
            "ETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
            "ETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\nCache-Control: max-age=60, stale-while-revalidate=300\r\nExpires: Wed, 01 Jan 2031 00:00:00 GMT\r\nVary: User-Agent\r\nX-Tile-Metadata: introduced-in-304\r\n",
            Duration::ZERO,
        );
        let directory = temp();
        let mut options = cache_options(&server, &directory);
        options.cache_fallback_days = 0;
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        let tile = Tile { z: 1, x: 1, y: 1 };
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        let original = layer.policies[&tile].bytes.clone();
        let fetched = layer.policies[&tile].metadata.fetched;
        std::thread::sleep(Duration::from_millis(1050));
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        let request = policy::request(&tile_url(&server.url, tile)).unwrap();
        let now = std::time::SystemTime::now();
        let metadata = &layer.policies[&tile].metadata;
        assert!(metadata.fresh(&request, now));
        assert_eq!(metadata.fetched, fetched);
        assert!(metadata.validated > fetched);
        for (name, value) in [
            ("expires", "Wed, 01 Jan 2031 00:00:00 GMT"),
            ("vary", "User-Agent"),
            ("x-tile-metadata", "introduced-in-304"),
        ] {
            assert!(
                metadata
                    .headers
                    .iter()
                    .any(|(key, text)| key == name && text == value)
            );
        }
        let mut different = policy::request(&tile_url(&server.url, tile)).unwrap();
        different
            .headers_mut()
            .insert("user-agent", "different-client".parse().unwrap());
        assert!(
            !metadata.usable(&different, now, 0),
            "new Vary must affect reuse"
        );
        let mut disk = disk::Disk::new(directory.clone(), u64::MAX);
        let persisted = disk.read(&server.url, tile, now).unwrap().unwrap();
        assert_eq!(persisted.bytes, original);
        assert_eq!(persisted.metadata.headers, metadata.headers);
        assert!(persisted.metadata.fresh(&request, now));
        assert!(layer.status()[0].contains("304=1"));
        assert!(layer.errors.is_empty(), "{:?}", layer.errors);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn osm_stops_when_disk_cache_cannot_be_written() {
        let server = Server::new();
        for path_error in [false, true] {
            let directory = temp();
            std::fs::write(&directory, b"not a directory").unwrap();
            let ctx = egui::Context::default();
            let mut layer = TileLayer {
                test_url: Some(server.url.clone()),
                ..Default::default()
            };
            let options = crate::settings::Options::default();
            layer.configure_options(
                &options,
                if path_error {
                    Err("settings directory unavailable".into())
                } else {
                    Ok(directory.clone())
                },
            );
            layer.traffic.lock().unwrap().visible = None;
            for x in 0..3 {
                layer.request(Tile { z: 2, x, y: 1 }, &ctx);
                wait(&mut layer, &ctx);
            }
            assert_eq!(layer.errors.len(), 1, "{:?}", layer.errors);
            assert_eq!(server.requests.load(Ordering::SeqCst), 0);
            assert!(layer.cache.is_empty());
            std::fs::remove_file(directory).unwrap();
        }
    }
    #[test]
    fn fresh_non_reusable_responses_display_with_and_without_disk() {
        for headers in [
            "Cache-Control: No-Store, Max-Age=60\r\n",
            "Cache-Control: No-Cache, Max-Age=60\r\n",
        ] {
            for disk_cache in [false, true] {
                let server = Server::with_cache_headers(headers);
                let directory = temp();
                let mut options = cache_options(&server, &directory);
                options.disk_cache = disk_cache;
                let ctx = egui::Context::default();
                let mut layer = TileLayer::default();
                layer.configure_options(&options, Ok(directory.clone()));
                let origin = llh_to_ecef([35.0, 139.0, 0.0]);
                let bounds = Bounds {
                    x: Range::new(-1.0, 1.0),
                    y: Range::new(-1.0, 1.0),
                };
                let visible =
                    working_tiles_at(origin, bounds, 500.0, options.tile_preset.zooms()).unwrap();
                for _ in 0..visible.len() {
                    layer.images(&ctx, origin, bounds, 500.0);
                    wait(&mut layer, &ctx);
                }
                assert_eq!(
                    layer.images(&ctx, origin, bounds, 500.0).len(),
                    visible.len()
                );
                assert_eq!(server.requests.load(Ordering::SeqCst), visible.len());
                for tile in &visible {
                    let stored = &layer.policies[tile];
                    let request = policy::request(&tile_url(&server.url, *tile)).unwrap();
                    assert!(
                        !stored
                            .metadata
                            .usable(&request, std::time::SystemTime::now(), 7)
                    );
                    if disk_cache {
                        let on_disk = disk::Disk::new(directory.clone(), u64::MAX)
                            .read(&server.url, *tile, std::time::SystemTime::now())
                            .unwrap();
                        assert_eq!(on_disk.is_some(), !headers.contains("No-Store"));
                    }
                }
                layer.pause();
                assert!(
                    layer.images(&ctx, origin, bounds, 500.0).is_empty(),
                    "returning to the view requires validation"
                );
                wait(&mut layer, &ctx);
                assert_eq!(server.requests.load(Ordering::SeqCst), visible.len());
                assert!(layer.errors.is_empty(), "{:?}", layer.errors);
                if disk_cache {
                    std::fs::remove_dir_all(directory).unwrap();
                }
            }
        }
    }
    #[test]
    fn stationary_no_cache_max_age_does_not_revalidate_each_second() {
        let server = Server::with_cache_headers(
            "Cache-Control: no-cache, max-age=60\r\nETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
        );
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        let origin = llh_to_ecef([35.0, 139.0, 0.0]);
        let bounds = Bounds {
            x: Range::new(-1.0, 1.0),
            y: Range::new(-1.0, 1.0),
        };
        let visible = working_tiles_at(origin, bounds, 500.0, options.tile_preset.zooms()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_millis(2300);
        while std::time::Instant::now() < deadline {
            layer.images(&ctx, origin, bounds, 500.0);
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(20));
        }
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), visible.len());
        assert!(layer.status()[0].contains("304=0"));
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn huge_and_invalid_age_are_safe_in_ui_evaluation_and_disk_readback() {
        for (age, fresh) in [
            ("18446744073709551615", false),
            ("+18446744073709551615", true),
        ] {
            let server =
                Server::with_cache_headers(&format!("Cache-Control: Max-Age=60\r\nAge: {age}\r\n"));
            let directory = temp();
            let options = cache_options(&server, &directory);
            let ctx = egui::Context::default();
            let mut layer = TileLayer::default();
            layer.configure_options(&options, Ok(directory.clone()));
            let origin = llh_to_ecef([35.0, 139.0, 0.0]);
            let bounds = Bounds {
                x: Range::new(-1.0, 1.0),
                y: Range::new(-1.0, 1.0),
            };
            layer.images(&ctx, origin, bounds, 500.0);
            wait(&mut layer, &ctx);
            // Exercise UI evaluation after resident time made either overflow
            // spelling panic; the leading-plus spelling is now ignored.
            std::thread::sleep(Duration::from_millis(1100));
            layer.images(&ctx, origin, bounds, 500.0);
            assert!(!layer.policies.is_empty());
            for (tile, stored) in &layer.policies {
                let request = policy::request(&tile_url(&server.url, *tile)).unwrap();
                assert_eq!(
                    stored
                        .metadata
                        .fresh(&request, std::time::SystemTime::now()),
                    fresh
                );
                let mut persisted = disk::Disk::new(directory.clone(), u64::MAX)
                    .read(&server.url, *tile, std::time::SystemTime::now())
                    .unwrap()
                    .unwrap();
                persisted.metadata.refresh_fallback(&request, 7);
                assert_eq!(
                    persisted
                        .metadata
                        .fresh(&request, std::time::SystemTime::now()),
                    fresh
                );
            }
            wait(&mut layer, &ctx);
            assert!(layer.errors.is_empty(), "{:?}", layer.errors);
            std::fs::remove_dir_all(directory).unwrap();
        }
    }
    #[test]
    fn validation_history_survives_invisible_arrivals_eviction_reset_and_clear() {
        let server = Server::with_responses(
            "Cache-Control: max-age=60, stale-while-revalidate=300\r\nAge: 100\r\n",
            "",
            Duration::from_millis(150),
        );
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        let tile = Tile { z: 18, x: 1, y: 1 };
        layer.request(tile, &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while server.requests.load(Ordering::SeqCst) == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        layer.pause();
        layer.reset();
        wait(&mut layer, &ctx);
        assert!(layer.cache.is_empty());
        let now = std::time::SystemTime::now();
        assert!(
            layer.traffic.lock().unwrap().history[&(options.map_url().into(), tile)].active(now)
        );
        assert!(
            disk::Disk::new(directory.clone(), u64::MAX)
                .read(options.map_url(), tile, now)
                .unwrap()
                .is_some(),
            "invisible successful responses must still persist"
        );
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert!(layer.policies.contains_key(&tile));
        for x in 2..=CACHE_SIZE as u32 + 1 {
            layer
                .sender
                .send(Arrival {
                    generation: layer.generation,
                    tile: Tile { z: 18, x, y: 1 },
                    result: Ok(Some(TileImage {
                        image: egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
                        stored: None,
                        fetched: false,
                    })),
                    complete: true,
                })
                .unwrap();
            layer.poll(&ctx);
        }
        assert!(
            !layer.policies.contains_key(&tile),
            "texture eviction also evicts its body"
        );
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        layer.clear_disk(Ok(directory.clone()), &ctx);
        while layer.maintenance_pending {
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        layer.traffic.lock().unwrap().visible = None;
        for _ in 0..5 {
            layer.request(tile, &ctx);
            wait(&mut layer, &ctx);
        }
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            1,
            "Clear cache must preserve cooldown even without a body"
        );
        assert_eq!(layer.disk_size(), Some(0));
        assert_eq!(layer.traffic.lock().unwrap().history.len(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn cancelled_generation_cannot_release_another_requests_reservation() {
        let server = Server::with_responses(
            "Cache-Control: max-age=60\r\nAge: 100\r\n",
            "",
            Duration::from_millis(400),
        );
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure(&server.url);
        let tile = Tile { z: 18, x: 1, y: 1 };
        layer.request(tile, &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while server.requests.load(Ordering::SeqCst) == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let owner = layer.generation;
        layer.reset();
        layer.traffic.lock().unwrap().visible = None;
        layer.request(tile, &ctx);
        while layer.pending.contains(&(layer.generation, tile)) {
            assert!(std::time::Instant::now() < deadline);
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            layer
                .traffic
                .lock()
                .unwrap()
                .in_flight
                .get(&(server.url.clone(), tile)),
            Some(&owner)
        );
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        assert!(layer.traffic.lock().unwrap().in_flight.is_empty());
        assert_eq!(
            layer.worker_starts, 1,
            "reset views wait for the owned request without duplicate workers"
        );
    }
    #[test]
    fn clear_during_fetch_keeps_history_and_does_not_restore_cleared_bodies() {
        for disk_cache in [false, true] {
            let server = Server::with_responses(
                "Cache-Control: max-age=60\r\nAge: 100\r\n",
                "",
                Duration::from_millis(400),
            );
            let directory = temp();
            let mut options = cache_options(&server, &directory);
            options.disk_cache = disk_cache;
            let ctx = egui::Context::default();
            let mut layer = TileLayer::default();
            layer.configure_options(&options, Ok(directory.clone()));
            layer.traffic.lock().unwrap().visible = None;
            let tile = Tile { z: 18, x: 1, y: 1 };
            layer.request(tile, &ctx);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while server.requests.load(Ordering::SeqCst) == 0 {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
            layer.clear_disk(Ok(directory.clone()), &ctx);
            while layer.maintenance_pending {
                assert!(std::time::Instant::now() < deadline);
                layer.poll(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            wait(&mut layer, &ctx);
            assert!(layer.cache.is_empty());
            assert_eq!(layer.traffic.lock().unwrap().history.len(), 1);
            assert!(
                disk::Disk::new(directory.clone(), u64::MAX)
                    .read(&options.tile_url, tile, std::time::SystemTime::now())
                    .unwrap()
                    .is_none()
            );
            layer.traffic.lock().unwrap().visible = None;
            layer.request(tile, &ctx);
            wait(&mut layer, &ctx);
            assert_eq!(server.requests.load(Ordering::SeqCst), 1);
            assert!(layer.errors.is_empty(), "{:?}", layer.errors);
            std::fs::remove_dir_all(directory).unwrap();
        }
    }
    #[test]
    fn sessions_beyond_history_capacity_keep_loading_without_worker_churn() {
        const LIMIT: usize = 3;
        const TOTAL: usize = LIMIT * 4;
        for disk_cache in [false, true] {
            let server = Server::with_cache_headers(
                "Cache-Control: max-age=60, stale-while-revalidate=300\r\nAge: 100\r\n",
            );
            let directory = temp();
            let mut options = cache_options(&server, &directory);
            options.disk_cache = disk_cache;
            let ctx = egui::Context::default();
            let mut layer = TileLayer::default();
            layer.configure_options(&options, Ok(directory.clone()));
            layer.traffic.lock().unwrap().history_limit = LIMIT;
            let tiles = (0..TOTAL as u32)
                .map(|x| Tile { z: 18, x, y: 1 })
                .collect::<Vec<_>>();
            let start = std::time::Instant::now();
            for (index, tile) in tiles.iter().enumerate() {
                let visible = Some(HashSet::from([*tile]));
                layer.visible = visible.clone();
                layer.traffic.lock().unwrap().visible = visible;
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                loop {
                    layer.request(*tile, &ctx);
                    layer.poll(&ctx);
                    assert!(layer.pending.len() <= CONCURRENT);
                    if layer.cache.iter().any(|(t, _)| t == tile) {
                        break;
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "new tiles must load after history fills"
                    );
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert_eq!(
                    layer.worker_starts,
                    index + 1,
                    "one worker per new tile, including while rate limited"
                );
                let traffic = layer.traffic.lock().unwrap();
                assert_eq!(traffic.history.len(), (index + 1).min(LIMIT));
                for recent in &tiles[(index + 1).saturating_sub(LIMIT)..=index] {
                    assert!(traffic.history.contains_key(&(server.url.clone(), *recent)));
                }
            }
            assert_eq!(server.requests.load(Ordering::SeqCst), TOTAL);
            assert!(
                layer.worker_starts
                    <= CONCURRENT
                        + (start.elapsed().as_nanos() / REQUEST_INTERVAL.as_nanos()) as usize
            );
            assert!(
                server
                    .log
                    .lock()
                    .unwrap()
                    .windows(2)
                    .all(|p| p[1].0.duration_since(p[0].0) >= Duration::from_millis(320))
            );
            for (tile, visible) in &layer.traffic.lock().unwrap().admissions {
                assert!(visible.as_ref().unwrap().contains(tile));
            }
            let recent = &tiles[TOTAL - LIMIT..];
            layer.visible = Some(recent.iter().copied().collect());
            layer.traffic.lock().unwrap().visible = layer.visible.clone();
            for _ in 0..100 {
                for tile in recent {
                    layer.request(*tile, &ctx);
                }
                layer.poll(&ctx);
            }
            assert_eq!(layer.worker_starts, TOTAL);
            layer.clear_disk(Ok(directory.clone()), &ctx);
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while layer.maintenance_pending {
                assert!(std::time::Instant::now() < deadline);
                layer.poll(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            layer.visible = Some(recent.iter().copied().collect());
            layer.traffic.lock().unwrap().visible = layer.visible.clone();
            for tile in recent {
                layer.request(*tile, &ctx);
                wait(&mut layer, &ctx);
            }
            let starts_after_clear = layer.worker_starts;
            assert!(
                starts_after_clear <= TOTAL + if disk_cache { LIMIT } else { 0 },
                "at most one cache lookup per recent tile after clearing bodies"
            );
            for _ in 0..100 {
                for tile in recent {
                    layer.request(*tile, &ctx);
                }
                layer.poll(&ctx);
            }
            assert_eq!(
                layer.worker_starts, starts_after_clear,
                "no repeated workers while recent tiles cool down after Clear"
            );
            assert_eq!(server.requests.load(Ordering::SeqCst), TOTAL);
            assert!(layer.errors.is_empty(), "{:?}", layer.errors);
            std::fs::remove_dir_all(directory).unwrap();
        }
    }
    #[test]
    fn full_history_always_learns_sidecars_and_admits_new_tiles() {
        let server = Server::with_cache_headers("Cache-Control: max-age=60\r\nAge: 100\r\n");
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let tile = Tile {
            z: 18,
            x: HISTORY_CAPACITY as u32,
            y: 1,
        };
        let request = policy::request(&tile_url(&server.url, tile)).unwrap();
        let response = http::Response::builder()
            .header("cache-control", "max-age=60")
            .header("age", "100")
            .body(())
            .unwrap();
        let now = std::time::SystemTime::now();
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let stored = disk::Stored {
            bytes: bytes.into_inner(),
            metadata: policy::metadata(&request, &response, now, 7, Duration::ZERO),
        };
        disk::Disk::new(directory.clone(), u64::MAX)
            .write(&server.url, tile, &stored)
            .unwrap();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        {
            let mut traffic = layer.traffic.lock().unwrap();
            traffic.visible = None;
            for x in 0..HISTORY_CAPACITY as u32 {
                traffic.remember(
                    (server.url.clone(), Tile { z: 18, x, y: 1 }),
                    Validation {
                        time: now - Duration::from_secs(HISTORY_CAPACITY as u64 - u64::from(x)),
                        interval: Duration::from_secs(7 * 86400),
                    },
                );
            }
        }
        layer.request(tile, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            0,
            "sidecar is still cooling down"
        );
        {
            let traffic = layer.traffic.lock().unwrap();
            assert_eq!(traffic.history.len(), HISTORY_CAPACITY);
            assert_eq!(
                traffic.history[&(server.url.clone(), tile)].time,
                now,
                "always insert learned sidecar times when full"
            );
            assert!(
                !traffic
                    .history
                    .contains_key(&(server.url.clone(), Tile { z: 18, x: 0, y: 1 })),
                "oldest validation is evicted"
            );
        }
        layer.clear_disk(Ok(directory.clone()), &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while layer.maintenance_pending {
            assert!(std::time::Instant::now() < deadline);
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        layer.traffic.lock().unwrap().visible = None;
        let starts = layer.worker_starts;
        for _ in 0..20 {
            layer.request(tile, &ctx);
            wait(&mut layer, &ctx);
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
        assert!(layer.worker_starts <= starts + 1);
        let next = Tile {
            x: tile.x + 1,
            ..tile
        };
        layer.request(next, &ctx);
        wait(&mut layer, &ctx);
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            1,
            "the production history limit must never reject a new tile"
        );
        let traffic = layer.traffic.lock().unwrap();
        assert_eq!(traffic.history.len(), HISTORY_CAPACITY);
        for recent in [tile, next] {
            assert!(
                traffic.history[&(server.url.clone(), recent)].active(std::time::SystemTime::now())
            );
        }
        drop(traffic);
        assert!(layer.errors.is_empty(), "{:?}", layer.errors);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn unwritable_cache_reports_one_error_and_keeps_fetching_without_disk() {
        let server = Server::new();
        let directory = temp();
        std::fs::write(&directory, b"not a directory").unwrap();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        layer.traffic.lock().unwrap().visible = None;
        for x in 0..3 {
            layer.request(Tile { z: 2, x, y: 1 }, &ctx);
            wait(&mut layer, &ctx);
        }
        assert_eq!(layer.errors.len(), 1);
        assert!(layer.errors[0].contains("running without disk cache"));
        assert_eq!(layer.cache.len(), 3);
        assert_eq!(server.requests.load(Ordering::SeqCst), 3);
        std::fs::remove_file(directory).unwrap();
    }
    #[test]
    fn pan_zoom_and_fix_center_playback_obey_visible_set_rate_and_validation_caps() {
        let server = Server::with_cache_headers(
            "Cache-Control: max-age=2, stale-while-revalidate=600\r\nAge: 100\r\nETag: \"tile\"\r\nLast-Modified: Tue, 31 Dec 2019 00:00:00 GMT\r\n",
        );
        let directory = temp();
        let options = cache_options(&server, &directory);
        let ctx = egui::Context::default();
        let mut layer = TileLayer::default();
        layer.configure_options(&options, Ok(directory.clone()));
        let origin = llh_to_ecef([35.0, 139.0, 0.0]);
        let mut viewport = crate::navigation::Viewport::default();
        viewport.track = Bounds {
            x: Range::new(-1.0, 1.0),
            y: Range::new(-1.0, 1.0),
        };
        let mut playback = crate::playback::Playback::default();
        playback.set_show_track(true);
        playback.set_animating(true, 0.0);
        let mut union = HashSet::new();
        let start = std::time::Instant::now();
        for frame in 0..150 {
            let elapsed = start.elapsed().as_secs_f64();
            if frame < 45 {
                playback.tick(elapsed, &options, 0, 1000);
                let east = playback.indices[0] as f64 * 10.0;
                playback.fixes(0, true).follow(
                    &mut viewport,
                    elapsed,
                    [Some(east), Some(east / 2.0), Some(0.0)],
                );
                let span = if frame < 15 {
                    2.0
                } else if frame < 30 {
                    100.0
                } else {
                    4.0
                };
                viewport.track.x = Range::new(
                    viewport.track.x.center() - span,
                    viewport.track.x.center() + span,
                );
                viewport.track.y = Range::new(
                    viewport.track.y.center() - span,
                    viewport.track.y.center() + span,
                );
            }
            let visible =
                working_tiles_at(origin, viewport.track, 500.0, options.tile_preset.zooms())
                    .unwrap();
            union.extend(visible.iter().copied());
            layer.images(&ctx, origin, viewport.track, 500.0);
            assert!(layer.pending.len() <= CONCURRENT);
            // Each request observed so far must have been visible when the gate
            // admitted it; the gate's own current-set check also covers queued pans.
            layer.poll(&ctx);
            std::thread::sleep(Duration::from_millis(40));
        }
        layer.pause();
        wait(&mut layer, &ctx);
        let traffic = layer.traffic.lock().unwrap();
        assert!(!traffic.admissions.is_empty());
        for (tile, visible) in &traffic.admissions {
            assert!(
                visible.as_ref().unwrap().contains(tile),
                "request must be visible at admission"
            );
        }
        drop(traffic);
        let log = server.log.lock().unwrap();
        let bound_from_views = union.len() * (1 + (start.elapsed().as_secs() / 2) as usize);
        let bound_from_rate = 1 + (start.elapsed().as_millis() / 334) as usize;
        assert!(log.len() <= bound_from_views.min(bound_from_rate));
        assert!(
            log.windows(2)
                .all(|pair| pair[1].0.duration_since(pair[0].0) >= Duration::from_millis(320))
        );
        let mut per_tile = std::collections::HashMap::<String, Vec<std::time::Instant>>::new();
        for (time, request) in log.iter() {
            let path = request
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap();
            let fields: Vec<_> = path.trim_start_matches('/').split('/').collect();
            let tile = Tile {
                z: fields[0].parse().unwrap(),
                x: fields[1].parse().unwrap(),
                y: fields[2].parse().unwrap(),
            };
            assert!(union.contains(&tile));
            per_tile.entry(path.into()).or_default().push(*time);
        }
        assert!(
            per_tile.values().any(|times| times.len() > 1),
            "stationary tiles must be revalidated"
        );
        for times in per_tile.values() {
            assert!(
                times
                    .windows(2)
                    .all(|p| p[1].duration_since(p[0]) >= Duration::from_millis(1990)),
                "Age-stale unchanged tile revalidated too often"
            );
        }
        assert!(layer.status()[0].contains("304="));
        assert!(layer.errors.is_empty(), "{:?}", layer.errors);
        drop(log);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
