//! Current-user Windows startup registration (no call happens until requested).
use std::{io, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status { Disabled, Enabled, OtherCommand, Isolated }

// The HKCU Run command has no inherited per-launch environment. A test or
// custom-data executable must not accidentally register an ordinary --live
// startup into the user's real Store or silently replace that installation.
fn startup_scope(isolated: bool, data_override: bool, ai_override: bool) -> io::Result<()> {
    if isolated || data_override || ai_override {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,
            "Windows startup is unavailable in isolated or custom-data launches. Use your normal installation."));
    }
    Ok(())
}
fn ensure_normal_launch() -> io::Result<()> {
    startup_scope(std::env::var_os("DEWPOINT_ISOLATED_LAUNCH").is_some(),
        std::env::var_os("DEWPOINT_DATA_DIR").is_some(),
        std::env::var_os("DEWPOINT_AI_DIR").is_some())
}

fn command(path: &Path) -> io::Result<String> {
    let text = path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Executable path is not valid Unicode"))?;
    if !path.is_absolute() || text.contains(['"', '\0']) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Expected an absolute, quote-free executable path"));
    }
    let cmd = format!("\"{text}\" --live");
    // HKCU Run documents a 260-character command-line limit.
    if cmd.encode_utf16().count() > 259 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Windows startup command exceeds 259 characters"));
    }
    Ok(cmd)
}

trait RunEntry {
    fn read(&self) -> io::Result<Option<String>>;
    fn write(&self, value: Option<&str>) -> io::Result<()>;
}
fn inspect(entry: &impl RunEntry, expected: &str) -> io::Result<Status> {
    Ok(match entry.read()? {
        None => Status::Disabled,
        Some(value) if value.eq_ignore_ascii_case(expected) => Status::Enabled,
        Some(_) => Status::OtherCommand,
    })
}
fn change(entry: &impl RunEntry, expected: &str, enabled: bool) -> io::Result<Status> {
    let previous = inspect(entry, expected)?;
    let desired = if enabled { Status::Enabled } else { Status::Disabled };
    if previous == Status::OtherCommand && !enabled {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Another Dewpoint installation owns this startup entry"));
    }
    if previous != desired {
        entry.write(enabled.then_some(expected))?;
    }
    let confirmed = inspect(entry, expected)?;
    if confirmed != desired {
        return Err(io::Error::other("Windows startup entry did not match the requested change"));
    }
    Ok(confirmed)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    const HKCU: isize = 0x80000001u32 as i32 as isize;
    const NOT_FOUND: i32 = 2;
    const REG_SZ: u32 = 1;
    const RRF_RT_REG_SZ: u32 = 2;
    const KEY_SET_VALUE: u32 = 2;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(root: isize, subkey: *const u16, value: *const u16, flags: u32, ty: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
        fn RegOpenKeyExW(root: isize, subkey: *const u16, options: u32, access: u32, result: *mut isize) -> i32;
        fn RegSetValueExW(key: isize, value: *const u16, reserved: u32, ty: u32, data: *const u8, size: u32) -> i32;
        fn RegDeleteValueW(key: isize, value: *const u16) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
    fn key_path() -> Vec<u16> { wide(r"Software\Microsoft\Windows\CurrentVersion\Run") }
    fn os_status(code: i32) -> io::Result<()> {
        if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code)) }
    }
    struct Key(isize);
    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: opened by RegOpenKeyExW and uniquely owned.
            unsafe { RegCloseKey(self.0) };
        }
    }
    pub(super) struct Entry;
    impl RunEntry for Entry {
        fn read(&self) -> io::Result<Option<String>> {
            let sub = key_path();
            let name = wide("Dewpoint");
            let mut bytes = 0u32;
            // SAFETY: NUL-terminated input buffers; writable size; no data destination.
            let status = unsafe { RegGetValueW(HKCU, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut bytes) };
            if status == NOT_FOUND { return Ok(None); }
            os_status(status)?;
            if bytes == 0 || bytes > 4096 || bytes % 2 != 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Malformed Dewpoint Run value size"));
            }
            let mut data = vec![0u16; bytes as usize / 2];
            // SAFETY: size matches the writable UTF-16 array, OS refuses oversize values.
            os_status(unsafe { RegGetValueW(HKCU, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut bytes) })?;
            if bytes % 2 != 0 || bytes as usize / 2 > data.len() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Malformed Dewpoint Run value"));
            }
            data.truncate(bytes as usize / 2);
            if data.pop() != Some(0) || data.contains(&0) {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "Malformed Dewpoint Run string"));
            }
            String::from_utf16(&data).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }
        fn write(&self, value: Option<&str>) -> io::Result<()> {
            let mut raw = 0isize;
            let sub = key_path();
            let name = wide("Dewpoint");
            // SAFETY: valid predefined key, NUL-terminated path, writable output handle.
            let status = unsafe { RegOpenKeyExW(HKCU, sub.as_ptr(), 0, KEY_SET_VALUE, &mut raw) };
            if status == NOT_FOUND && value.is_none() { return Ok(()); }
            os_status(status)?;
            let key = Key(raw);
            match value {
                Some(value) => {
                    let data = wide(value);
                    // SAFETY: key is alive, NUL-terminated name and data; byte count is bounded by command().
                    os_status(unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_SZ, data.as_ptr().cast(), data.len() as u32 * 2) })
                }
                None => {
                    // SAFETY: key and name remain alive. Missing value is already disabled.
                    let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
                    if status == NOT_FOUND { Ok(()) } else { os_status(status) }
                }
            }
        }
    }
}

pub fn status(path: &Path) -> io::Result<Status> {
    if ensure_normal_launch().is_err() { return Ok(Status::Isolated); }
    let expected = command(path)?;
    #[cfg(windows)] { inspect(&windows::Entry, &expected) }
    #[cfg(not(windows))] { let _ = expected; Err(io::Error::new(io::ErrorKind::Unsupported, "Windows only")) }
}
pub fn set(path: &Path, enabled: bool) -> io::Result<Status> {
    ensure_normal_launch()?;
    let expected = command(path)?;
    #[cfg(windows)] { change(&windows::Entry, &expected, enabled) }
    #[cfg(not(windows))] { let _ = (expected, enabled); Err(io::Error::new(io::ErrorKind::Unsupported, "Windows only")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    #[derive(Default)]
    struct Mock { value: RefCell<Option<String>>, writes: Cell<u32>, ignore_write: Cell<bool>, fail: Cell<bool> }
    impl RunEntry for Mock {
        fn read(&self) -> io::Result<Option<String>> { Ok(self.value.borrow().clone()) }
        fn write(&self, value: Option<&str>) -> io::Result<()> {
            self.writes.set(self.writes.get() + 1);
            if self.fail.get() { return Err(io::Error::other("denied")); }
            if !self.ignore_write.get() { *self.value.borrow_mut() = value.map(str::to_owned); }
            Ok(())
        }
    }
    #[cfg(windows)]
    #[test]
    fn command_quotes_space_and_unicode() {
        let path = Path::new(r"C:\Users\名前\My Program\dewpoint.exe");
        assert_eq!(command(path).unwrap(), "\"C:\\Users\\名前\\My Program\\dewpoint.exe\" --live");
        assert!(command(Path::new("dewpoint.exe")).is_err());
        assert!(command(&Path::new(r"C:\").join("a".repeat(260))).is_err());
    }
    #[test]
    fn isolated_or_custom_store_cannot_admit_windows_startup_change() {
        assert!(startup_scope(false, false, false).is_ok());
        for (isolated, data, ai) in [(true,false,false),(false,true,false),(false,false,true),(true,true,true)] {
            let entry = Mock::default();
            let result = startup_scope(isolated, data, ai).and_then(|()| change(&entry, "expected", true));
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(entry.writes.get(), 0);
        }
    }
    #[test]
    fn explicit_toggle_and_idempotent_no_writes() {
        let entry = Mock::default();
        assert_eq!(inspect(&entry, "expected").unwrap(), Status::Disabled);
        assert_eq!(change(&entry, "expected", true).unwrap(), Status::Enabled);
        assert_eq!(change(&entry, "expected", true).unwrap(), Status::Enabled);
        assert_eq!(entry.writes.get(), 1);
        assert_eq!(change(&entry, "expected", false).unwrap(), Status::Disabled);
        assert_eq!(entry.writes.get(), 2);
    }
    #[test]
    fn stale_entry_not_removed_and_explicit_enable_replaces() {
        let entry = Mock::default();
        *entry.value.borrow_mut() = Some("old".into());
        assert_eq!(inspect(&entry, "new").unwrap(), Status::OtherCommand);
        assert!(change(&entry, "new", false).is_err());
        assert_eq!(entry.writes.get(), 0);
        assert_eq!(change(&entry, "new", true).unwrap(), Status::Enabled);
    }
    #[test]
    fn failed_and_unconfirmed_writes_are_not_reported_as_success() {
        let entry = Mock::default();
        entry.fail.set(true);
        assert!(change(&entry, "expected", true).is_err());
        entry.fail.set(false);
        entry.ignore_write.set(true);
        assert!(change(&entry, "expected", true).is_err());
        assert_eq!(inspect(&entry, "expected").unwrap(), Status::Disabled);
    }
}

