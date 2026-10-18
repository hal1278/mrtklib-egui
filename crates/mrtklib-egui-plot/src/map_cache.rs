//! Plain tile files and JSON policy sidecars. Called only by map workers.
use http_cache_semantics::CachePolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Metadata {
    pub policy: CachePolicy,
    #[serde(default)]
    pub response_delay: std::time::Duration,
    pub headers: Vec<(String, String)>,
    pub fetched: SystemTime,
    pub validated: SystemTime,
    pub used: SystemTime,
}
pub(super) struct Stored {
    pub bytes: Vec<u8>,
    pub metadata: Metadata,
}
pub(super) struct Disk {
    directory: PathBuf,
    limit: u64,
    ready: bool,
    pub disabled: bool,
    pub size: Option<u64>,
}
const README: &str = "This is mrtklib-egui-plot's map tile cache.\nIt can be deleted; visible tiles will be fetched again when Map is on.\nTile usage remains subject to each provider's terms and attribution requirements.\n";
impl Disk {
    pub fn new(directory: PathBuf, limit: u64) -> Self {
        Self {
            directory,
            limit,
            ready: false,
            disabled: false,
            size: None,
        }
    }
    fn init(&mut self) -> io::Result<()> {
        if self.ready {
            return Ok(());
        }
        fs::create_dir_all(&self.directory)?;
        let readme = self.directory.join("README.txt");
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&readme)
        {
            Ok(mut file) => {
                std::io::Write::write_all(&mut file, README.as_bytes())?;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !fs::read_to_string(&readme)?
                    .starts_with("This is mrtklib-egui-plot's map tile cache.")
                {
                    return Err(io::Error::other(
                        "cache directory has an unrelated README.txt",
                    ));
                }
            }
            Err(error) => return Err(error),
        }
        self.ready = true;
        self.trim()?;
        Ok(())
    }
    pub fn verify_writable(&mut self) -> io::Result<()> {
        self.init()?;
        // A readable, pre-existing README does not prove directory writability.
        // Only workers call this, under the cache's I/O mutex.
        let probe = self.directory.join(format!(
            "write-probe-{}.tmp",
            mrtklib_egui_supervisor::generate_token()
        ));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)?;
        fs::remove_file(probe)
    }
    fn path(&self, template: &str, tile: super::Tile) -> PathBuf {
        let hash = format!("{:x}", Sha256::digest(template.as_bytes()));
        let extension = if template
            .split('?')
            .next()
            .is_some_and(|p| p.ends_with(".jpg") || p.ends_with(".jpeg"))
        {
            "jpg"
        } else {
            "png"
        };
        self.directory
            .join(hash)
            .join(tile.z.to_string())
            .join(tile.x.to_string())
            .join(format!("{}.{extension}", tile.y))
    }
    pub fn read(
        &mut self,
        template: &str,
        tile: super::Tile,
        now: SystemTime,
    ) -> io::Result<Option<Stored>> {
        self.init()?;
        let path = self.path(template, tile);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let sidecar = path.with_extension("meta");
        let mut metadata: Metadata = match fs::read(&sidecar) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            // Incomplete pairs are cache misses, not valid stored responses.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::remove_file(path)?;
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        metadata.used = now;
        fs::write(sidecar, serde_json::to_vec(&metadata)?)?;
        Ok(Some(Stored { bytes, metadata }))
    }
    pub fn write(&mut self, template: &str, tile: super::Tile, stored: &Stored) -> io::Result<()> {
        self.init()?;
        let path = self.path(template, tile);
        if !stored.metadata.policy.is_storable() {
            self.remove(&path)?;
        } else {
            fs::create_dir_all(path.parent().unwrap())?;
            // Delete old metadata first: an interrupted write must never associate
            // a new body with an older body's validators.
            remove_if_present(&path.with_extension("meta"))?;
            fs::write(&path, &stored.bytes)?;
            fs::write(
                path.with_extension("meta"),
                serde_json::to_vec(&stored.metadata)?,
            )?;
        }
        self.trim()
    }
    pub fn update(&mut self, template: &str, tile: super::Tile, stored: &Stored) -> io::Result<()> {
        self.init()?;
        let path = self.path(template, tile);
        match fs::metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.write(template, tile, stored);
            }
            Err(error) => return Err(error),
        }
        if stored.metadata.policy.is_storable() {
            fs::write(
                path.with_extension("meta"),
                serde_json::to_vec(&stored.metadata)?,
            )?;
        } else {
            self.remove(&path)?;
        }
        self.trim()
    }
    pub fn invalidate(&mut self, template: &str, tile: super::Tile) -> io::Result<()> {
        self.init()?;
        self.remove(&self.path(template, tile))?;
        self.trim()
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        remove_if_present(&path.with_extension("meta"))?;
        remove_if_present(path)
    }
    fn trim(&mut self) -> io::Result<()> {
        let mut entries = Vec::new();
        tile_files(&self.directory, &self.directory, &mut entries)?;
        let mut total = 0;
        let mut tiles = Vec::new();
        for path in entries {
            let sidecar = path.with_extension("meta");
            let size = fs::metadata(&path)?.len()
                + match fs::metadata(&sidecar) {
                    Ok(m) => m.len(),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
                    Err(e) => return Err(e),
                };
            total += size;
            let used = match fs::read(sidecar) {
                Ok(bytes) => {
                    serde_json::from_slice::<Metadata>(&bytes)
                        .map_err(io::Error::other)?
                        .used
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => SystemTime::UNIX_EPOCH,
                Err(e) => return Err(e),
            };
            tiles.push((used, path, size));
        }
        tiles.sort_by_key(|(used, _, _)| *used);
        for (_, path, size) in tiles {
            if total <= self.limit {
                break;
            }
            self.remove(&path)?;
            total -= size;
        }
        self.size = Some(total);
        Ok(())
    }
    pub fn touch(
        &mut self,
        template: &str,
        tiles: &[super::Tile],
        now: SystemTime,
    ) -> io::Result<()> {
        self.init()?;
        for &tile in tiles {
            let sidecar = self.path(template, tile).with_extension("meta");
            let bytes = match fs::read(&sidecar) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let mut metadata: Metadata =
                serde_json::from_slice(&bytes).map_err(io::Error::other)?;
            metadata.used = now;
            fs::write(sidecar, serde_json::to_vec(&metadata)?)?;
        }
        Ok(())
    }
    pub fn clear(&mut self) -> io::Result<()> {
        self.init()?;
        let mut entries = Vec::new();
        tile_files(&self.directory, &self.directory, &mut entries)?;
        for path in entries {
            self.remove(&path)?;
        }
        self.size = Some(0);
        Ok(())
    }
}
fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
fn tile_files(root: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            tile_files(root, &entry.path(), files)?;
        } else if kind.is_file()
            && matches!(
                entry.path().extension().and_then(|e| e.to_str()),
                Some("png" | "jpg")
            )
        {
            let path = entry.path();
            let parts: Vec<_> = path.strip_prefix(root).unwrap().iter().collect();
            if parts.len() == 4
                && parts[0]
                    .to_str()
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && parts[1..3]
                    .iter()
                    .all(|s| s.to_str().is_some_and(|s| s.parse::<u32>().is_ok()))
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.parse::<u32>().is_ok())
            {
                files.push(path);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    const TEMPLATE: &str = "http://localhost/{z}/{x}/{y}.png";
    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!(
            "plot-map-cache-{}",
            mrtklib_egui_supervisor::generate_token()
        ))
    }
    fn stored(now: SystemTime) -> Stored {
        let request = http::Request::get("http://localhost/1/2/3.png")
            .body(())
            .unwrap();
        let response = http::Response::builder()
            .header("cache-control", "max-age=60")
            .header("etag", "\"tile\"")
            .body(())
            .unwrap();
        Stored {
            bytes: vec![42; 100],
            metadata: Metadata {
                response_delay: std::time::Duration::ZERO,
                policy: CachePolicy::new_options(
                    &request,
                    &response,
                    now,
                    http_cache_semantics::CacheOptions {
                        shared: false,
                        ..Default::default()
                    },
                ),
                headers: vec![("cache-control".into(), "max-age=60".into())],
                fetched: now,
                validated: now,
                used: now,
            },
        }
    }
    #[test]
    fn plain_files_readme_policy_round_trip_lru_and_clear() {
        let directory = temp();
        let mut disk = Disk::new(directory.clone(), u64::MAX);
        assert!(!directory.exists(), "construction must do no I/O");
        let tile = super::super::Tile { z: 1, x: 2, y: 3 };
        let now = SystemTime::now();
        let a = stored(now);
        disk.write(TEMPLATE, tile, &a).unwrap();
        let path = disk.path(TEMPLATE, tile);
        assert_eq!(
            path.strip_prefix(&directory).unwrap().components().count(),
            4
        );
        assert_eq!(path.extension().unwrap(), "png");
        assert!(
            fs::read_to_string(directory.join("README.txt"))
                .unwrap()
                .contains("can be deleted")
        );
        let read = disk.read(TEMPLATE, tile, now).unwrap().unwrap();
        assert_eq!(read.bytes, a.bytes);
        assert_eq!(
            serde_json::to_value(&read.metadata).unwrap(),
            serde_json::to_value(&a.metadata).unwrap()
        );
        let size_one = disk.size.unwrap();
        let other = super::super::Tile { x: 3, ..tile };
        disk.write(TEMPLATE, other, &stored(now + Duration::from_secs(1)))
            .unwrap();
        disk.read(TEMPLATE, tile, now + Duration::from_secs(2))
            .unwrap();
        disk.limit = size_one + 50;
        disk.trim().unwrap();
        assert!(disk.read(TEMPLATE, other, now).unwrap().is_none());
        assert!(disk.read(TEMPLATE, tile, now).unwrap().is_some());
        fs::write(directory.join("keep.png"), b"unrelated").unwrap();
        let before = fs::read(&path).unwrap();
        let mut updated = a;
        updated.metadata.validated = now + Duration::from_secs(3);
        disk.update(TEMPLATE, tile, &updated).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "304 updates metadata without a body write"
        );
        disk.clear().unwrap();
        assert_eq!(disk.size, Some(0));
        assert!(disk.read(TEMPLATE, tile, now).unwrap().is_none());
        assert!(directory.join("README.txt").exists());
        assert!(directory.join("keep.png").exists());
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn validation_after_eviction_retains_complete_cache_pairs() {
        let directory = temp();
        let mut disk = Disk::new(directory.clone(), u64::MAX);
        let tile = super::super::Tile { z: 1, x: 1, y: 1 };
        let stored = stored(SystemTime::now());
        disk.write(TEMPLATE, tile, &stored).unwrap();
        disk.limit = 0;
        disk.trim().unwrap();
        disk.limit = u64::MAX;
        disk.update(TEMPLATE, tile, &stored).unwrap();
        assert_eq!(
            disk.read(TEMPLATE, tile, SystemTime::now())
                .unwrap()
                .unwrap()
                .bytes,
            stored.bytes
        );
        disk.invalidate(TEMPLATE, tile).unwrap();
        assert_eq!(disk.size, Some(0));
        assert!(!disk.path(TEMPLATE, tile).with_extension("meta").exists());
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn jpeg_extension_and_unwritable_directory_error() {
        let directory = temp();
        fs::write(&directory, b"not a directory").unwrap();
        let mut disk = Disk::new(directory.clone(), 1_000);
        let tile = super::super::Tile { z: 1, x: 2, y: 3 };
        assert_eq!(
            disk.path("http://localhost/{z}/{x}/{y}.jpg", tile)
                .extension()
                .unwrap(),
            "jpg"
        );
        assert!(disk.read(TEMPLATE, tile, SystemTime::now()).is_err());
        fs::remove_file(directory).unwrap();
    }
}
