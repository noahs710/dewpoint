//! OS-boundary helpers for the native Dewpoint executable.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(windows)]
pub mod speech_worker;
pub mod windows_startup;
#[cfg(windows)]
pub mod update_shell_icons;

/// Legacy and Rune use the same mutex. Keep the handle alive until the engine
/// and its services have shut down; never open the Store on a duplicate launch.
pub struct LiveInstance {
    #[cfg(windows)]
    handle: std::num::NonZeroIsize,
}

#[cfg(windows)]
mod windows_instance {
    use super::LiveInstance;
    use std::{ffi::c_void, io, num::NonZeroIsize, ptr};
    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(attributes: *const c_void, initial_owner: i32, name: *const u16) -> isize;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(parent: isize, text: *const u16, title: *const u16, style: u32) -> i32;
    }

    pub(super) fn acquire(name: &str) -> io::Result<LiveInstance> {
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: The UTF-16 string is terminated and alive for both OS calls. Read
        // GetLastError immediately, before allocation or any other OS call.
        let (raw, error) = unsafe {
            let raw = CreateMutexW(ptr::null(), 0, name.as_ptr());
            (raw, GetLastError())
        };
        let handle =
            NonZeroIsize::new(raw).ok_or_else(|| io::Error::from_raw_os_error(error as i32))?;
        let instance = LiveInstance { handle };
        if error == ERROR_ALREADY_EXISTS {
            // ERROR_ALREADY_EXISTS: drop this reference only, not the other process's.
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Dewpoint is already running. Close the other instance (including its tray icon), then try again.",
            ));
        }
        Ok(instance)
    }

    impl Drop for LiveInstance {
        fn drop(&mut self) {
            // SAFETY: Exactly one valid handle owned by this RAII guard; not a mutex ownership lock.
            unsafe { CloseHandle(self.handle.get()) };
        }
    }

    pub(super) fn startup_error(message: &str) {
        let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        let title: Vec<u16> = "Dewpoint".encode_utf16().chain(Some(0)).collect();
        // SAFETY: Both UTF-16 buffers are terminated and alive during the synchronous call;
        // null owner is supported. No pointer escapes the call.
        unsafe { MessageBoxW(0, text.as_ptr(), title.as_ptr(), 0x10) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn duplicate_handle_is_rejected_and_name_reusable_after_drop() {
            let name = format!("Local\\DewpointRuneUnitTest-{}", std::process::id());
            let first = acquire(&name).unwrap();
            assert!(
                matches!(acquire(&name), Err(err) if err.kind() == io::ErrorKind::AlreadyExists)
            );
            drop(first);
            assert!(acquire(&name).is_ok());
        }
    }
}

impl LiveInstance {
    /// Acquire exclusive normal-app instance admission on Windows before opening data.
    /// Returns an error if a legacy or current UI already owns the named mutex.
    pub fn acquire() -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            windows_instance::acquire("Local\\DewpointSingleInstance")
        }
        #[cfg(not(windows))]
        {
            Ok(Self {})
        }
    }
}

/// Report a launch rejection visibly even from a Windows GUI-subsystem executable.
pub fn show_startup_error(message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    windows_instance::startup_error(message);
}

/// Read-only platform window observations for the owned Rune surface.
#[cfg(windows)]
pub fn native_visibility_observed(handle:&rune::WindowHandle)->bool {
    use rune::raw_window_handle::RawWindowHandle;
    #[link(name="user32")]
    unsafe extern "system" {
        fn IsWindowVisible(hwnd:isize)->i32;
        fn IsIconic(hwnd:isize)->i32;
    }
    handle.with_raw_handle(|raw| match raw.as_raw() {
        RawWindowHandle::Win32(w)=> {
            // SAFETY: SDK lends a live owned HWND, used only within its
            // lifetime for read-only Win32 window-state queries.
            unsafe { IsWindowVisible(w.hwnd.get())!=0 && IsIconic(w.hwnd.get())==0 }
        }
        _=>false,
    }).unwrap_or(false)
}
#[cfg(not(windows))]
pub fn native_visibility_observed(_handle:&rune::WindowHandle)->bool { true }
#[cfg(windows)]
pub fn native_focus_observed(handle:&rune::WindowHandle)->bool {
    use rune::raw_window_handle::RawWindowHandle;
    #[link(name="user32")]
    unsafe extern "system" { fn GetForegroundWindow()->isize; }
    handle.with_raw_handle(|raw| match raw.as_raw() {
        RawWindowHandle::Win32(w)=> {
            // SAFETY: no arguments; compares against the borrowed owned HWND
            // without changing foreground activation or retaining the handle.
            let foreground=unsafe { GetForegroundWindow() };
            foreground!=0 && foreground==w.hwnd.get()
        }
        _=>false,
    }).unwrap_or(false)
}
#[cfg(not(windows))]
pub fn native_focus_observed(_handle:&rune::WindowHandle)->bool { false }

#[cfg(windows)]
pub fn shortcut(key:u64)->bool{
    if !(1..=3).contains(&key){return false;}
    #[link(name="user32")]
    unsafe extern "system" { fn GetAsyncKeyState(key:i32)->i16; }
    unsafe{ GetAsyncKeyState(0x11)<0 && GetAsyncKeyState(0x10)<0 && GetAsyncKeyState(0x76+key as i32)<0 }
}
#[cfg(not(windows))]
pub fn shortcut(_:u64)->bool{false}

#[cfg(windows)]
static REPLY: std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
#[cfg(windows)]
pub fn interrupt(){
    REPLY.fetch_add(1,std::sync::atomic::Ordering::SeqCst);
}
#[cfg(windows)]
static SPEAKING:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
#[cfg(windows)]
pub fn speaking()->bool { SPEAKING.load(std::sync::atomic::Ordering::SeqCst)>0 }
#[cfg(not(windows))]
pub fn speaking()->bool {false}
#[cfg(windows)]
pub fn speak(text:String,index:u64){
    use std::sync::atomic::Ordering::SeqCst;
    use windows::{core::{HSTRING,PCWSTR},Win32::{Media::Speech::*,System::Com::*}};
    let id=REPLY.fetch_add(1,SeqCst).wrapping_add(1);
    SPEAKING.fetch_add(1,SeqCst);
    std::thread::spawn(move||unsafe{
        if CoInitializeEx(None,COINIT_APARTMENTTHREADED).is_err(){SPEAKING.fetch_sub(1,SeqCst);return}
        let _=(||->windows::core::Result<()>{
            let voice:ISpVoice=CoCreateInstance(&SpVoice,None,CLSCTX_INPROC_SERVER)?;
            if index>0 {
                let category:ISpObjectTokenCategory=CoCreateInstance(&SpObjectTokenCategory,None,CLSCTX_INPROC_SERVER)?;
                category.SetId(SPCAT_VOICES,false)?;
                let tokens=category.EnumTokens(PCWSTR::null(),PCWSTR::null())?;
                if let Ok(token)=tokens.Item((index-1) as u32){voice.SetVoice(&token)?;}
            }
            if REPLY.load(SeqCst)!=id{return Ok(())}
            voice.Speak(&HSTRING::from(text),(SPF_IS_NOT_XML.0|SPF_ASYNC.0) as u32,None)?;
            for _ in 0..400 {
                if REPLY.load(SeqCst)!=id {break}
                if (windows::core::Interface::vtable(&voice).WaitUntilDone)(windows::core::Interface::as_raw(&voice),30)==windows::core::HRESULT(0){return Ok(())}
            }
            voice.Speak(PCWSTR::null(),SPF_PURGEBEFORESPEAK.0 as u32,None)
        })();
        CoUninitialize();
        SPEAKING.fetch_sub(1,SeqCst);
    });
}