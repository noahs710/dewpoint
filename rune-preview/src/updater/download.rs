use rune_update::{
    feed::{CheckCtx, Feed, FeedOutcome, GitHubReleasesFeed},
    model::{Checksum, UpdateError},
    transport::{HttpRequest, HttpResponse, Transport, TransportError, UreqTransport},
};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_CACHE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Asset {
    checksum: Checksum,
    size: u64,
    kind: &'static str,
}

pub(super) struct ReleaseSource {
    feed: GitHubReleasesFeed,
    http: UreqTransport,
    dir: PathBuf,
    assets: Mutex<Vec<(String, Asset)>>,
    resumed_at: std::sync::atomic::AtomicU64,
}

impl ReleaseSource {
    pub(super) fn resumed_bytes(&self) -> u64 {
        self.resumed_at.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub(super) fn new(feed: GitHubReleasesFeed, data: PathBuf) -> Self {
        Self {
            feed,
            http: UreqTransport::new(),
            dir: data.join("update-cache"),
            assets: Mutex::default(),
            resumed_at: Default::default(),
        }
    }
}

impl Feed for ReleaseSource {
    fn id(&self) -> &str {
        self.feed.id()
    }

    fn external_artifact_url(&self, ctx: &CheckCtx<'_>, target: &str) -> Option<String> {
        self.feed.external_artifact_url(ctx, target)
    }

    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let outcome = self.feed.check(ctx)?;
        let mut assets = Vec::new();
        if let FeedOutcome::Available(candidate) = &outcome {
            for payload in candidate.offer.payload.iter().chain(&candidate.fallback) {
                assets.push((
                    payload.url.clone(),
                    Asset {
                        checksum: payload.checksum,
                        size: payload.size,
                        kind: "package",
                    },
                ));
                for patch in &payload.deltas {
                    assets.push((
                        patch.url.clone(),
                        Asset {
                            checksum: patch.checksum,
                            size: patch.size,
                            kind: "delta",
                        },
                    ));
                }
            }
        }
        if let Ok(mut current) = self.assets.lock() {
            *current = assets;
        }
        Ok(outcome)
    }
}

impl Transport for ReleaseSource {
    fn get(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.resumed_at
            .store(0, std::sync::atomic::Ordering::Relaxed);
        let asset = self.assets.lock().ok().and_then(|assets| {
            assets
                .iter()
                .find(|(url, _)| *url == req.url)
                .map(|(_, a)| *a)
        });
        let Some(asset) = asset.filter(|a| (1..=MAX_CACHE_BYTES).contains(&a.size)) else {
            return self.http.get(req);
        };
        if self.feed.latest_download_url().as_deref() == Some(req.url.as_str())
            || req
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("range"))
            || fs::create_dir_all(&self.dir).is_err()
            || super::update_root_policy::plain(&self.dir, true).is_err()
        {
            return self.http.get(req);
        }

        let mut paths = ["a", "b"].map(|slot| self.dir.join(format!("{}-{slot}.part", asset.kind)));
        let mut prefix = asset.prefix(&paths[0]);
        let other = asset.prefix(&paths[1]);
        if other.as_ref().map(|p| p.0) > prefix.as_ref().map(|p| p.0) {
            paths.swap(0, 1);
            prefix = other;
        } else {
            drop(other);
        }
        let mut request = req.clone();
        if let Some((offset, _)) = &prefix {
            request
                .headers
                .push(("Range".into(), format!("bytes={offset}-")));
        }
        let mut response = self.http.get(&request)?;
        match (response.status, prefix) {
            (206, Some((offset, file))) if valid_range(&response, offset, asset.size) => {
                self.resumed_at
                    .store(offset, std::sync::atomic::Ordering::Relaxed);
                response.status = 200;
                response.headers.retain(|(name, _)| {
                    !name.eq_ignore_ascii_case("content-range")
                        && !name.eq_ignore_ascii_case("content-length")
                });
                response
                    .headers
                    .push(("Content-Length".into(), asset.size.to_string()));
                response.body = Box::new(file.take(offset).chain(response.body));
            }
            (206 | 416, _) => {
                clear(&paths);
                return Err(TransportError::Network(
                    "Invalid update range. Retry to download from the start.".into(),
                ));
            }
            (200, _) => clear(&paths),
            _ => return Ok(response),
        }
        if let Ok(file) = asset.start(&paths[1]) {
            response.body = Box::new(CachedBody {
                inner: response.body,
                file: Some(file),
                remaining: asset.size,
                paths,
            });
        }
        Ok(response)
    }
}

fn valid_range(response: &HttpResponse, offset: u64, total: u64) -> bool {
    let expected = format!("bytes {offset}-{}/{total}", total - 1);
    let mut ranges = response
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-range"));
    ranges
        .next()
        .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case(&expected))
        && ranges.next().is_none()
        && response
            .header("content-length")
            .is_none_or(|v| v.parse() == Ok(total - offset))
        && response
            .header("content-encoding")
            .is_none_or(|v| v.eq_ignore_ascii_case("identity"))
}

impl Asset {
    fn prefix(self, path: &Path) -> Option<(u64, File)> {
        super::update_root_policy::plain(path, false).ok()?;
        let mut file = File::open(path).ok()?;
        let expected = self.checksum.as_bytes();
        let size = file
            .metadata()
            .ok()?
            .len()
            .checked_sub(expected.len() as u64)?;
        if !(1..self.size).contains(&size) {
            return None;
        }
        let mut header = [0; 64];
        file.read_exact(&mut header[..expected.len()]).ok()?;
        (&header[..expected.len()] == expected).then_some((size, file))
    }

    fn start(self, path: &Path) -> io::Result<File> {
        remove(path);
        let mut file = File::create_new(path)?;
        file.write_all(self.checksum.as_bytes())?;
        Ok(file)
    }
}

fn remove(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        eprintln!("Could not remove partial update: {err}");
    }
}

fn clear(paths: &[PathBuf; 2]) {
    paths.iter().for_each(|path| remove(path));
}

struct CachedBody {
    inner: Box<dyn Read + Send>,
    file: Option<File>,
    remaining: u64,
    paths: [PathBuf; 2],
}

impl Read for CachedBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.remaining = self.remaining.saturating_sub(count as u64);
        if self.remaining == 0 && self.file.is_some() {
            self.file = None;
            clear(&self.paths);
        } else if let Some(file) = &mut self.file
            && file.write_all(&buf[..count]).is_err()
        {
            self.file = None;
            remove(&self.paths[1]);
        }
        Ok(count)
    }
}

#[cfg(all(test, debug_assertions))]
mod tests;
