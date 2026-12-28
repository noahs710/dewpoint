use super::*;
use rune_update::{
    config::UpdaterConfig,
    engine::UpdateEngine,
    model::{BuildChannel, InstallKind, TargetArch, TargetOs, TargetPlatform},
    store::MemoryUpdateStore,
};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Arc,
    time::Duration,
};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "dewpoint-update-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const TARGET: TargetPlatform = {
    TargetPlatform {
        os: TargetOs::Windows,
        arch: TargetArch::X86_64,
        install: InstallKind::WindowsBundle,
    }
};
const FIXTURE_KEY: [u8; 32] = [
    101, 53, 106, 58, 173, 200, 34, 188, 124, 106, 185, 10, 108, 18, 176, 155, 85, 29, 79, 198,
    100, 117, 220, 109, 91, 93, 86, 211, 28, 41, 131, 237,
];
const SHA: &str = "bef57ec7f53a6d40beb640a780a639c83bc29ac8a9816f1fc6c5c6dcd93c4721";

fn response(status: &str, headers: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n{body}")
}

fn download(dir: &Path, base: &str) -> Result<PathBuf, UpdateError> {
    let source = Arc::new(ReleaseSource::new(
        GitHubReleasesFeed::latest_download("test", "project").with_web_base(base),
        dir.to_owned(),
    ));
    let engine = UpdateEngine::new(
        UpdaterConfig::new("Dewpoint", "1.0.0")
            .with_channels(BuildChannel::Stable, "stable")
            .with_trust(rune_update::trust::TrustPolicy {
                ed25519_public_keys: vec![FIXTURE_KEY],
                signature_mode: rune_update::trust::SignatureMode::Required,
                enforce_monotonic_sequence: true,
                ..Default::default()
            }),
        source.clone(),
        source,
        Arc::new(MemoryUpdateStore::new(Default::default())),
    );
    let FeedOutcome::Available(candidate) = engine.check_feed(TARGET, &["windows-x86_64"])? else {
        panic!("expected a newer package")
    };
    let payload = candidate.offer.payload.unwrap();
    engine.download_verified_payload(&payload, dir, "verified.zip", |_| {})
}

fn exercise(replies: &[(&str, &str, &str, &str, bool)]) {
    let sandbox = Sandbox::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let manifest = serde_json::json!({
        "schema":1, "app":"Dewpoint", "artifact":"dewpoint", "channel":"stable", "sequence":2,
        "release":{"version":"2.0.0","rollout_percent":100,"targets":{"windows-x86_64":{
            "url":"release.zip","size":6,"sha256":SHA,"signature":"fB9OC88GdcAx2FtXK+ZBSsfEltjVFNvy7rbiDEsbozyQM/qLSDHX8SuAqxGse5LePrlkAtvgqumSd4CUHCg8DA=="
        }}}
    })
    .to_string();
    {
        let replies_owned: Vec<_> = replies
            .iter()
            .map(|&(_, status, headers, body, _)| response(status, headers, body))
            .collect();
        let worker = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for asset_reply in replies_owned {
                for reply in [
                    response(
                        "200 OK",
                        &format!("Content-Length: {}\r\n", manifest.len()),
                        &manifest,
                    ),
                    asset_reply,
                ] {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let request = BufReader::new(&socket)
                        .lines()
                        .map(Result::unwrap)
                        .take_while(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n");
                    requests.push(request.to_ascii_lowercase());
                    socket.write_all(reply.as_bytes()).unwrap();
                }
            }
            requests
        });
        for &(_, _, _, _, success) in replies {
            let result = download(&sandbox.0, &base);
            if success {
                assert_eq!(fs::read(result.unwrap()).unwrap(), b"abcdef");
                fs::remove_file(sandbox.0.join("verified.zip")).unwrap();
            } else {
                assert!(result.is_err());
                assert!(!sandbox.0.join("verified.zip").exists());
            }
        }
        let requests = worker.join().unwrap();
        for (pair, &(range, ..)) in requests.chunks_exact(2).zip(replies) {
            assert!(pair[0].contains("/latest.json "));
            assert!(!pair[0].contains("\nrange:"));
            assert!(pair[1].contains("/release.zip "));
            let actual = pair[1]
                .lines()
                .find_map(|l| l.strip_prefix("range: "))
                .unwrap_or("");
            assert_eq!(actual, range);
        }
    }
}

const CUT: (&str, &str, &str, &str, bool) = ("", "200 OK", "Content-Length: 6\r\n", "abc", false);
const FULL: (&str, &str, &str, &str, bool) =
    ("", "200 OK", "Content-Length: 6\r\n", "abcdef", true);
const REST: &str = "Content-Length: 3\r\nContent-Range: bytes 3-5/6\r\n";

#[test]
fn new_engine_requests_only_missing_bytes_and_clears_completed_cache() {
    exercise(&[
        CUT,
        ("bytes=3-", "206 Partial Content", REST, "def", true),
        FULL,
    ]);
}

#[test]
fn server_ignoring_range_replaces_partial_body() {
    exercise(&[
        CUT,
        (
            "bytes=3-",
            "200 OK",
            "Content-Length: 6\r\n",
            "abcdef",
            true,
        ),
    ]);
}

#[test]
fn corrupted_resumed_body_is_rejected_and_next_attempt_starts_clean() {
    exercise(&[
        CUT,
        ("bytes=3-", "206 Partial Content", REST, "dex", false),
        FULL,
    ]);
}

#[test]
fn incorrect_range_never_reaches_staging() {
    exercise(&[
        CUT,
        (
            "bytes=3-",
            "206 Partial Content",
            "Content-Length: 3\r\nContent-Range: bytes 2-4/6\r\n",
            "def",
            false,
        ),
        FULL,
    ]);
}

#[test]
fn repeated_interruptions_preserve_all_received_bytes() {
    exercise(&[
        CUT,
        ("bytes=3-", "206 Partial Content", REST, "d", false),
        (
            "bytes=4-",
            "206 Partial Content",
            "Content-Length: 2\r\nContent-Range: bytes 4-5/6\r\n",
            "ef",
            true,
        ),
    ]);
}
#[test]
#[ignore = "Downloads signed GitHub release assets into a temporary directory"]
fn published_release_resumes_package_and_delta_with_signature_checks() {
    use crate::updater::RELEASE_PUBLIC_KEY;
    use rune_update::transport::copy_verified;
    use rune_update::trust::{SignatureMode, TrustPolicy};
    let sandbox = Sandbox::new();
    let source = Arc::new(ReleaseSource::new(
        GitHubReleasesFeed::latest_download("noahs710", "dewpoint"),
        sandbox.0.clone(),
    ));
    let config = UpdaterConfig::new("Dewpoint", "1.0.0")
        .with_channels(BuildChannel::Stable, "stable")
        .with_trust(TrustPolicy {
            ed25519_public_keys: vec![RELEASE_PUBLIC_KEY],
            signature_mode: SignatureMode::Required,
            enforce_monotonic_sequence: true,
            ..Default::default()
        });
    let engine = UpdateEngine::new(
        config,
        source.clone(),
        source.clone(),
        Arc::new(MemoryUpdateStore::new(Default::default())),
    );
    let FeedOutcome::Available(candidate) = engine.check_feed(TARGET, &["windows-x86_64"]).unwrap()
    else {
        panic!("expected a signed published release")
    };
    engine.verify_candidate(&candidate, None).unwrap();
    let package = candidate.offer.payload.as_ref().unwrap();
    let patch = package.deltas.first().expect("expected a signed patch");
    engine.verify_delta(&candidate, patch).unwrap();
    for (url, size, checksum) in [
        (&package.url, package.size, package.checksum),
        (&patch.url, patch.size, patch.checksum),
    ] {
        let req = HttpRequest {
            url: url.clone(),
            headers: vec![("User-Agent".into(), "dewpoint-update-check".into())],
            timeout: Some(Duration::from_secs(90)),
        };
        let mut prefix = [0; 65536];
        let mut first = source.get(&req).unwrap();
        assert_eq!(first.status, 200);
        first.body.read_exact(&mut prefix).unwrap();
        drop(first);
        let resumed = source.get(&req).unwrap();
        assert_eq!(
            source
                .resumed_at
                .swap(0, std::sync::atomic::Ordering::Relaxed),
            65536
        );
        assert_eq!(resumed.status, 200);
        let count =
            copy_verified(resumed.body, &mut io::sink(), size, checksum, |_, _| {}).unwrap();
        assert_eq!(count, size);
        assert_eq!(fs::read_dir(&source.dir).unwrap().count(), 0);
        eprintln!("Verified {}: {count} bytes", candidate.offer.version);
    }
}

#[test]
fn stale_range_is_dropped_after_416() {
    exercise(&[
        CUT,
        (
            "bytes=3-",
            "416 Range Not Satisfiable",
            "Content-Length: 0\r\n",
            "",
            false,
        ),
        FULL,
    ]);
}

#[test]
fn ambiguous_partial_responses_never_reach_the_verifier() {
    for headers in [
        "Content-Range: bytes 3-5/6\r\nContent-Range: bytes 3-5/6\r\n",
        "Content-Range: bytes 3-5/7\r\n",
        "Content-Range: bytes 3-5/6\r\nContent-Encoding: gzip\r\n",
        "Content-Range: bytes 3-5/6\r\nContent-Length: 2\r\n",
        "Content-Length: 3\r\n",
    ] {
        exercise(&[
            CUT,
            ("bytes=3-", "206 Partial Content", headers, "def", false),
            FULL,
        ]);
    }
}

#[test]
fn interrupted_transfer_survives_a_temporary_server_failure() {
    exercise(&[
        CUT,
        (
            "bytes=3-",
            "503 Service Unavailable",
            "Content-Length: 0\r\n",
            "",
            false,
        ),
        ("bytes=3-", "206 Partial Content", REST, "def", true),
    ]);
}

#[test]
fn cache_from_another_release_is_never_used_as_a_prefix() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("obsolete.part");
    let mut saved = vec![1; 32];
    saved.extend_from_slice(b"abc");
    fs::write(&path, saved).unwrap();
    let asset = Asset {
        checksum: Checksum::from_hex_sha256(SHA).unwrap(),
        size: 6,
        kind: "package",
    };
    assert!(asset.prefix(&path).is_none());
}
