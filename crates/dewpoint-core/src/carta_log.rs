use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::{mpsc, OnceLock},
    time::Instant,
};

// These diagnostic payloads are intentionally consumed by derived Debug below;
// Rust's dead-code lint deliberately ignores reads from derived implementations.
#[derive(Debug)]
pub(crate) enum Event {
    ScanRequested,
    AdapterUnavailable,
    ScanFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    NoAdvertisements,
    NoCartaFound,
    UnrecognizedVendorData,
    CartaAdvertisement,
    Selected,
    LinkBusy,
    LinkAttempt,
    LinkRetry,
    LinkFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    Connected,
    DiscoveryFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    ChannelRejected(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    StreamFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    SubscribeFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    Subscribed,
    HandshakeSent,
    HandshakeFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    ReadFallback,
    ReadFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] BriefError),
    ReadNoStatus,
    ReadStatus,
    OtherNotification,
    MalformedStatus,
    FirstStatus,
    Streaming,
    StatusExpired,
    StatusResumed,
    LinkLost,
    StreamEnded,
    Closed,
}

/// Diagnostics carry only closed error categories, never raw platform strings.
/// Punctuation filtering is insufficient: ordinary ASCII may contain device
/// identifiers, names, filesystem paths or data from an untrusted BLE error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BriefError {
    Timeout, Disconnected, Bluetooth, Protocol, Pairing, Unsupported,
    Invalid, Io, Storage, Interrupted, Rejected, Other,
}

pub(crate) fn brief(text: impl AsRef<str>) -> BriefError {
    let text = text.as_ref();
    match text {
        "device timed out" => BriefError::Timeout,
        "device not connected" => BriefError::Disconnected,
        "interrupted" => BriefError::Interrupted,
        s if s.starts_with("bluetooth: ") => BriefError::Bluetooth,
        s if s.starts_with("protocol: ") => BriefError::Protocol,
        s if s.starts_with("pairing needed: ") => BriefError::Pairing,
        s if s.starts_with("unsupported device: ") => BriefError::Unsupported,
        s if s.starts_with("invalid input: ") => BriefError::Invalid,
        s if s.starts_with("io: ") => BriefError::Io,
        s if s.starts_with("storage: ") => BriefError::Storage,
        s if s.starts_with("device rejected command") || s.starts_with("Device rejected the command") => BriefError::Rejected,
        _ => BriefError::Other,
    }
}

const MAX_REPORT_BYTES: u64 = 1024 * 1024;
const LIMIT_NOTICE: &str = "--- report size limit reached; choose a new report file ---\n";

/// Respect the user's report destination and existing contents. Never truncate
/// or rename a user-provided path. Stop appending after a fixed allowance and
/// reserve space for one explicit limit notice.
struct ReportWriter {
    file: File,
    limit: u64,
    stopped: bool,
}
impl ReportWriter {
    fn open(path: &Path, limit: u64) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self { file, limit, stopped: false })
    }

    fn line(&mut self, line: &str) -> io::Result<bool> {
        if self.stopped { return Ok(false); }
        // Includes headers, newlines and reports from earlier runs. The app's
        // single owned report writer is the only producer within one process.
        let size = self.file.metadata()?.len();
        let remaining = self.limit.saturating_sub(size);
        let need = line.len() as u64;
        if need.saturating_add(LIMIT_NOTICE.len() as u64) > remaining {
            self.stopped = true;
            if LIMIT_NOTICE.len() as u64 <= remaining {
                self.file.write_all(LIMIT_NOTICE.as_bytes())?;
            }
            return Ok(false);
        }
        self.file.write_all(line.as_bytes())?;
        Ok(true)
    }
}

fn writer() -> Option<mpsc::SyncSender<(Instant, Event)>> {
    let path = std::env::var_os("DEWPOINT_CARTA_LOG").filter(|s| !s.is_empty())?;
    let start = Instant::now();
    let (tx, rx) = mpsc::sync_channel::<(Instant, Event)>(64);
    std::thread::Builder::new()
        .name("carta-diagnostics".into())
        .spawn(move || {
            let Ok(mut report) = ReportWriter::open(Path::new(&path), MAX_REPORT_BYTES) else {
                return;
            };
            if !matches!(report.line(&format!(
                "--- run {}  core {} ---\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                env!("CARGO_PKG_VERSION"),
            )), Ok(true)) { return; }
            for (time, event) in rx {
                let elapsed = time.saturating_duration_since(start).as_millis();
                if !matches!(report.line(&format!("{elapsed:>8} ms  {event:?}\n")), Ok(true)) {
                    break;
                }
            }
        })
        .ok()?;
    Some(tx)
}

static SINK: OnceLock<Option<mpsc::SyncSender<(Instant, Event)>>> = OnceLock::new();

pub(crate) fn record(event: Event) {
    if let Some(tx) = SINK.get_or_init(writer) {
        let _ = tx.try_send((Instant::now(), event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn brief_cannot_leak_ascii_identifiers_or_payloads() {
        assert_eq!(brief("device timed out"), BriefError::Timeout);
        assert_eq!(brief("bluetooth: PrivateDevice 00:11:22:AA:BB:CC"), BriefError::Bluetooth);
        assert_eq!(brief(r"io: C:\Users\Alice\secret.json"), BriefError::Io);
        assert_eq!(brief("HELLO_1234567890 00 ff"), BriefError::Other);
        assert_eq!(format!("{:?}", Event::LinkFailed(brief("bluetooth: SecretName"))), "LinkFailed(Bluetooth)");
    }
    #[test]
    fn report_appends_within_cap_and_preserves_existing_bytes() {
        let path = std::env::temp_dir().join(format!("dewpoint-carta-report-{}.txt", uuid::Uuid::new_v4()));
        let prefix = b"existing report\n";
        std::fs::write(&path, prefix).unwrap();
        let limit = 128;
        let mut writer = ReportWriter::open(&path, limit).unwrap();
        assert!(writer.line("valid event\n").unwrap());
        assert!(!writer.line(&"x".repeat(100)).unwrap());
        assert!(!writer.line("another event\n").unwrap());
        drop(writer);
        let actual = std::fs::read(&path).unwrap();
        assert!(actual.starts_with(prefix));
        assert!(actual.ends_with(LIMIT_NOTICE.as_bytes()));
        assert!(actual.len() as u64 <= limit);
        // A future run cannot exceed the allowance or overwrite old bytes.
        let mut writer = ReportWriter::open(&path, limit).unwrap();
        assert!(!writer.line(&"x".repeat(100)).unwrap());
        drop(writer);
        assert_eq!(std::fs::read(&path).unwrap(), actual);
        std::fs::remove_file(path).unwrap();
    }
}
