//! App-scoped GPU defaults and Windows debug policy for Rune.
//! The app starts directly on its automatically selected GPU on Windows; SDK environment
//! overrides still win. A debug child receives only WGPU_VALIDATION=0 when needed.
use std::{ffi::OsStr, process::Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AppGpuPolicy {
    cpu_first: rune::CpuFirst,
    power_preference: Option<rune::wgpu::PowerPreference>,
}

fn app_gpu_policy(windows: bool) -> AppGpuPolicy {
    if windows {
        AppGpuPolicy {
            cpu_first: rune::CpuFirst::Off,
            power_preference: Some(rune::wgpu::PowerPreference::HighPerformance),
        }
    } else {
        AppGpuPolicy {
            cpu_first: rune::CpuFirst::Auto,
            power_preference: None,
        }
    }
}

fn configure_cpu_first<S: 'static>(app: rune::App<S>, policy: AppGpuPolicy) -> rune::App<S> {
    app.cpu_first(policy.cpu_first)
}

/// Apply Windows GPU-first defaults to every primary app launch (debug and release).
/// Rune still accepts RUNE_CPU_FIRST, WGPU_ADAPTER_NAME, and WGPU_POWER_PREF overrides.
pub fn configure_app<S: 'static>(app: rune::App<S>) -> rune::App<S> {
    let policy = app_gpu_policy(cfg!(target_os = "windows"));
    if let Some(preference) = policy.power_preference {
        rune::set_gpu_power_preference(preference);
    }
    configure_cpu_first(app, policy)
}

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
    fn windows_defaults_to_gpu_first_and_high_performance() {
        let policy = app_gpu_policy(true);
        assert_eq!(policy.cpu_first, rune::CpuFirst::Off);
        assert_eq!(
            policy.power_preference,
            Some(rune::wgpu::PowerPreference::HighPerformance)
        );
        assert!(!policy.cpu_first.opens_on_cpu(false, false, false));
    }

    #[test]
    fn non_windows_keeps_safe_cpu_first_startup() {
        let policy = app_gpu_policy(false);
        assert_eq!(policy.cpu_first, rune::CpuFirst::Auto);
        assert_eq!(policy.power_preference, None);
    }

    #[test]
    fn rune_cpu_first_environment_values_override_the_app_default() {
        let default = app_gpu_policy(true).cpu_first;
        for (raw, expected) in [
            ("0", rune::CpuFirst::Off),
            ("off", rune::CpuFirst::Off),
            ("only", rune::CpuFirst::Only),
            ("auto", rune::CpuFirst::Auto),
            ("gpu", rune::CpuFirst::Gpu),
            ("prefer-gpu", rune::CpuFirst::Gpu),
            ("unknown", rune::CpuFirst::Off),
        ] {
            assert_eq!(default.resolve(Some(raw)), expected, "RUNE_CPU_FIRST={raw}");
        }
        assert_eq!(default.resolve(None), rune::CpuFirst::Off);
    }

    #[test]
    fn app_builder_receives_the_windows_gpu_first_default() {
        let app = rune::App::new(rune::AppSpec::new(
            "policy",
            (1.0, 1.0),
            || (),
            |_, _| rune::el(),
        ));
        let app = configure_cpu_first(app, app_gpu_policy(true));
        assert_eq!(app.cpu_first, rune::CpuFirst::Off);
    }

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
