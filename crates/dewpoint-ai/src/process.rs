use std::{
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const MAX_OUTPUT_BYTES: usize = 256 * 1024;

/// Drain continuously so a noisy child cannot deadlock on its stdout pipe.
/// Keep the retained output bounded even if its actual output is larger.
fn drain_bounded(mut pipe: impl Read) -> Result<Vec<u8>, String> {
    let mut retained = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = pipe
            .read(&mut buffer)
            .map_err(|e| format!("reading local AI: {e}"))?;
        if n == 0 {
            break;
        }
        let remaining = MAX_OUTPUT_BYTES.saturating_sub(retained.len());
        retained.extend_from_slice(&buffer[..n.min(remaining)]);
    }
    if retained.len() == MAX_OUTPUT_BYTES {
        return Err("Local AI produced excessive output.".into());
    }
    Ok(retained)
}

fn spawn_reader(pipe: impl Read + Send + 'static) -> Result<mpsc::Receiver<Result<Vec<u8>, String>>, String> {
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("dewpoint-ai-output".into())
        .spawn(move || { let _ = send.send(drain_bounded(pipe)); })
        .map_err(|e| format!("starting output reader: {e}"))?;
    Ok(receive)
}

fn finish_reader(receive: mpsc::Receiver<Result<Vec<u8>, String>>, start: Instant, timeout: Duration, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    loop {
        if cancel() { return Err("Local AI request cancelled.".into()); }
        if start.elapsed() >= timeout { return Err("Local AI output timed out.".into()); }
        match receive.recv_timeout(Duration::from_millis(25)) {
            Ok(result) => return result.and_then(|bytes| String::from_utf8(bytes).map_err(|_| "Local AI returned invalid UTF-8.".into())),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Local AI output reader stopped.".into()),
        }
    }
}

pub(crate) fn run(command: &mut Command, timeout: Duration, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    run_inner(command, timeout, cancel, false).map(|(stdout, _)| stdout)
}

/// Diagnostics are drained independently with the same output and time limits.
/// Never expose raw runtime logs or paths as an assistant reply.
pub(crate) fn run_with_diagnostics(command: &mut Command, timeout: Duration, cancel: &dyn Fn() -> bool) -> Result<(String, String), String> {
    run_inner(command, timeout, cancel, true)
}

fn run_inner(command: &mut Command, timeout: Duration, cancel: &dyn Fn() -> bool, diagnostics: bool) -> Result<(String, String), String> {
    if cancel() { return Err("Local AI request cancelled.".into()); }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(if diagnostics { Stdio::piped() } else { Stdio::null() });
    let start = Instant::now();
    let mut child = command.spawn().map_err(|e| format!("starting local AI: {e}"))?;
    let readers = (|| {
        let stdout = spawn_reader(child.stdout.take().ok_or("Local AI output pipe unavailable.")?)?;
        let stderr = if diagnostics {
            Some(spawn_reader(child.stderr.take().ok_or("Local AI diagnostic pipe unavailable.")?)?)
        } else { None };
        Ok::<_, String>((stdout, stderr))
    })();
    let (stdout, stderr) = match readers {
        Ok(readers) => readers,
        Err(err) => { let _ = child.kill(); let _ = child.wait(); return Err(err); }
    };
    loop {
        if cancel() || start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancel() { "Local AI request cancelled.".into() } else { format!("Local AI timed out after {}s.", timeout.as_secs()) });
        }
        #[cfg(windows)]
        match wait_for_exit(&mut child, 25) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(err) => { let _ = child.kill(); let _ = child.wait(); return Err(err); }
        }
        #[cfg(not(windows))]
        std::thread::sleep(Duration::from_millis(25));
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() { return Err(format!("Local AI exited with {status}.")); }
                let output = finish_reader(stdout, start, timeout, cancel)?;
                let log = match stderr { Some(reader) => finish_reader(reader, start, timeout, cancel)?, None => String::new() };
                return Ok((output, log));
            }
            Ok(None) => {}
            Err(err) => { let _ = child.kill(); let _ = child.wait(); return Err(format!("waiting for local AI: {err}")); }
        }
    }
}

/// Block until the child exits or the short polling slice elapses, so
/// completion is observed immediately instead of after a fixed sleep.
#[cfg(windows)]
fn wait_for_exit(child: &mut std::process::Child, timeout_ms: u32) -> Result<bool, String> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
    }
    // SAFETY: the process handle stays valid while child is alive.
    let waited = unsafe { WaitForSingleObject(child.as_raw_handle().cast(), timeout_ms) };
    match waited {
        0 => Ok(true),
        258 => Ok(false),
        code => Err(format!("waiting for local AI: wait failed ({code})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_reader_drains_and_rejects_excess() {
        assert_eq!(drain_bounded(&b"hello"[..]).unwrap(), b"hello");
        let mut too_large = std::io::Cursor::new(vec![7u8; MAX_OUTPUT_BYTES + 8192]);
        assert!(drain_bounded(&mut too_large).is_err());
        assert_eq!(too_large.position() as usize, MAX_OUTPUT_BYTES + 8192);
    }
    #[test]
    fn diagnostic_pre_cancel_does_not_spawn() {
        let mut command = Command::new("synthetic-nonexistent-executable-never-launched");
        assert_eq!(run_with_diagnostics(&mut command, Duration::from_secs(1), &|| true).unwrap_err(), "Local AI request cancelled.");
    }

    #[test]
    fn pre_cancel_does_not_spawn() {
        let mut command = Command::new("synthetic-nonexistent-executable-never-launched");
        assert_eq!(
            run(&mut command, Duration::from_secs(1), &|| true).unwrap_err(),
            "Local AI request cancelled."
        );
    }

    #[cfg(windows)]
    #[test]
    fn wait_for_exit_reports_completed_child() {
        let mut child = Command::new("cmd")
            .args(["/C", "exit", "0"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut exited = false;
        while Instant::now() < deadline {
            if wait_for_exit(&mut child, 50).unwrap() { exited = true; break; }
        }
        let _ = child.wait();
        assert!(exited);
    }
}
