use std::{
    fs::OpenOptions,
    io::Write,
    sync::{mpsc, OnceLock},
    time::Instant,
};

// These diagnostic payloads are intentionally consumed by derived Debug below;
// Rust's dead-code lint deliberately ignores reads from derived implementations.
#[derive(Debug)]
pub(crate) enum Event {
    ScanRequested,
    AdapterUnavailable,
    ScanFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    NoAdvertisements,
    NoCartaFound,
    UnrecognizedVendorData,
    CartaAdvertisement,
    Selected,
    LinkBusy,
    LinkAttempt,
    LinkRetry,
    LinkFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    Connected,
    DiscoveryFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    ChannelRejected(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    StreamFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    SubscribeFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    Subscribed,
    HandshakeSent,
    HandshakeFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
    ReadFallback,
    ReadFailed(#[expect(dead_code, reason = "printed by diagnostic Debug formatter")] String),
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

/// Short printable error text for the report. Keeps ASCII letters, digits and common
/// punctuation only, drops everything else and caps length so no identifiers or packets leak.
pub(crate) fn brief(text: impl AsRef<str>) -> String {
    let mut out = String::new();
    for ch in text.as_ref().chars() {
        if out.len() >= 96 {
            out.push_str("...");
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.' | ':' | '/' | '(' | ')') {
            out.push(ch);
        } else {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

fn writer() -> Option<mpsc::SyncSender<(Instant, Event)>> {
    let path = std::env::var_os("DEWPOINT_CARTA_LOG").filter(|s| !s.is_empty())?;
    let start = Instant::now();
    let (tx, rx) = mpsc::sync_channel::<(Instant, Event)>(64);
    std::thread::Builder::new()
        .name("carta-diagnostics".into())
        .spawn(move || {
            let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
                return;
            };
            let _ = writeln!(
                file,
                "--- run {}  core {} ---",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                env!("CARGO_PKG_VERSION"),
            );
            for (time, event) in rx {
                let elapsed = time.saturating_duration_since(start).as_millis();
                if writeln!(file, "{elapsed:>8} ms  {event:?}").is_err() {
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
    use super::brief;
    #[test]
    fn brief_is_short_ascii_and_drops_symbols() {
        assert_eq!(brief("TimedOut(12s)"), "TimedOut(12s)");
        assert_eq!(brief("bad\tname\x01\u{00e9}"), "bad name");
        let long = "x".repeat(200);
        let out = brief(long);
        assert!(out.len() <= 99 && out.ends_with("..."));
    }
}
