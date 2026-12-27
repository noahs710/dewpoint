//! App-scoped Windows debug launch policy for Rune's diagnosed D3D12 debug validation failure.
//! Release builds keep the SDK's ordinary non-debug defaults; explicit user overrides always win.
//! A child process receives only WGPU_VALIDATION=0; no global/system environment or driver changes.
use std::{ffi::OsStr, process::Command};
fn needs_default(
    windows: bool,
    debug: bool,
    validation_present: bool,
    cpu_first: Option<&OsStr>,
) -> bool {
    windows
        && debug
        && !validation_present
        && !cpu_first.is_some_and(|v| v.to_string_lossy().eq_ignore_ascii_case("only"))
}
/// Call at the very beginning of main, before any engine, window, or thread is created.
/// Parent waits for the identical executable's child and forwards the exit code. Explicit
/// validation env presence makes recursion impossible and preserves user override semantics.
pub fn start_child_if_needed() -> Option<i32> {
    if !needs_default(
        cfg!(target_os = "windows"),
        cfg!(debug_assertions),
        [
            "WGPU_VALIDATION",
            "WGPU_GPU_BASED_VALIDATION",
            "WGPU_INSTANCE_FLAGS",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some()),
        std::env::var_os("RUNE_CPU_FIRST").as_deref(),
    ) {
        return None;
    }
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Dewpoint Rune launch path unavailable: {e}");
            return Some(1);
        }
    };
    let mut cmd = Command::new(exe);
    cmd.args(std::env::args_os().skip(1))
        .env("WGPU_VALIDATION", "0");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    } // CREATE_NO_WINDOW: no extra child console
    eprintln!(
        "Dewpoint Rune debug launch: process-local WGPU_VALIDATION=0 (DX12 compatibility; explicit user overrides respected)."
    );
    match cmd.status() {
        Ok(status) => Some(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("Dewpoint Rune child launch failed: {e}");
            Some(1)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_debug_windows_default() {
        assert!(needs_default(true, true, false, None));
        assert!(!needs_default(false, true, false, None));
        assert!(!needs_default(true, false, false, None));
        assert!(!needs_default(true, true, true, None));
        assert!(!needs_default(true, true, false, Some(OsStr::new("only"))));
        assert!(!needs_default(true, true, false, Some(OsStr::new("ONLY"))));
        assert!(needs_default(true, true, false, Some(OsStr::new("auto"))));
    }
}
