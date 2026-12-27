//! Minimal Windows shell shortcut (.lnk) writer with arguments, adapted from the vendored
//! `rune-update` crate's `win_install::shortcut` module (same project, same COM helpers).
//! `rune-update`'s helper does not set arguments, and Dewpoint shortcuts must pass `--live`.

#![allow(unsafe_code)]

use core::ffi::c_void;
use core::marker::PhantomData;
use core::mem::size_of;
use core::ptr;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;

use rune_core::com::{
    ComInterface, ComPtr, ComResult, Guid, HResult, IUnknownVtbl, PropVariant, co_create,
};
use rune_win32::Win32::Foundation::PROPERTYKEY;
use rune_win32::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
};
use rune_win32::core::{BOOL, GUID, PCWSTR, PWSTR};

const CLSID_SHELL_LINK: Guid = Guid::from_u128(0x00021401_0000_0000_c000_000000000046);
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

#[repr(C)]
#[allow(non_snake_case)]
struct IShellLinkWVtbl {
    base: IUnknownVtbl,
    GetPath: unsafe extern "system" fn(*mut c_void, PWSTR, i32, *mut c_void, u32) -> HResult,
    _get_id_list: usize,
    _set_id_list: usize,
    _get_description: usize,
    SetDescription: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HResult,
    _get_working_directory: usize,
    SetWorkingDirectory: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HResult,
    _get_arguments: usize,
    SetArguments: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HResult,
    _get_hotkey: usize,
    _set_hotkey: usize,
    _get_show_cmd: usize,
    _set_show_cmd: usize,
    _get_icon_location: usize,
    SetIconLocation: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HResult,
    _set_relative_path: usize,
    _resolve: usize,
    SetPath: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HResult,
}

struct IShellLinkW;

// SAFETY: vtable layout matches the Windows SDK IShellLinkW (21 slots, IUnknown at offset 0).
unsafe impl ComInterface for IShellLinkW {
    type Vtbl = IShellLinkWVtbl;
    const IID: Guid = Guid::from_u128(0x000214f9_0000_0000_c000_000000000046);
}

#[repr(C)]
struct IPersistVtbl {
    base: IUnknownVtbl,
    _get_class_id: usize,
}

#[repr(C)]
#[allow(non_snake_case)]
struct IPersistFileVtbl {
    base: IPersistVtbl,
    _is_dirty: usize,
    Load: unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HResult,
    Save: unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HResult,
    _save_completed: usize,
    _get_cur_file: usize,
}

struct IPersistFile;

// SAFETY: vtable layout matches IPersistFile (9 slots, IUnknown at offset 0).
unsafe impl ComInterface for IPersistFile {
    type Vtbl = IPersistFileVtbl;
    const IID: Guid = Guid::from_u128(0x0000010b_0000_0000_c000_000000000046);
}

#[repr(C)]
#[allow(non_snake_case)]
struct IPropertyStoreVtbl {
    base: IUnknownVtbl,
    _get_count: usize,
    _get_at: usize,
    _get_value: usize,
    SetValue:
        unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *const rune_win32::Win32::System::Com::StructuredStorage::PROPVARIANT) -> HResult,
    Commit: unsafe extern "system" fn(*mut c_void) -> HResult,
}

struct IPropertyStore;

// SAFETY: vtable layout matches IPropertyStore (8 slots, IUnknown at offset 0).
unsafe impl ComInterface for IPropertyStore {
    type Vtbl = IPropertyStoreVtbl;
    const IID: Guid = Guid::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
}

const _: () = {
    const PTR: usize = size_of::<usize>();
    assert!(size_of::<IShellLinkWVtbl>() == 21 * PTR);
    assert!(size_of::<IPersistFileVtbl>() == 9 * PTR);
    assert!(size_of::<IPropertyStoreVtbl>() == 8 * PTR);
};

fn wide_nul(s: &OsStr) -> ComResult<Vec<u16>> {
    let mut wide = Vec::with_capacity(s.len() + 1);
    for unit in s.encode_wide() {
        if unit == 0 {
            return Err(HResult::E_INVALIDARG);
        }
        wide.push(unit);
    }
    wide.push(0);
    Ok(wide)
}

struct CoGuard {
    needs_uninit: bool,
    _not_send_sync: PhantomData<*const ()>,
}

impl CoGuard {
    fn init() -> ComResult<Self> {
        // SAFETY: initializes COM on this thread; RPC_E_CHANGED_MODE means COM is already active.
        match HResult(unsafe { CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) }) {
            HResult::S_OK | HResult::S_FALSE => Ok(Self {
                needs_uninit: true,
                _not_send_sync: PhantomData,
            }),
            HResult::RPC_E_CHANGED_MODE => Ok(Self {
                needs_uninit: false,
                _not_send_sync: PhantomData,
            }),
            err => Err(err),
        }
    }
}

impl Drop for CoGuard {
    fn drop(&mut self) {
        if self.needs_uninit {
            // SAFETY: matches the successful CoInitializeEx on this exact thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Creates a `.lnk` at `path` targeting `target` with `arguments`, working folder `workdir`,
/// AppUserModelID `app_id`, description `description` and the target's own icon.
pub fn create(
    path: &Path,
    target: &Path,
    arguments: &str,
    app_id: &str,
    description: &str,
    workdir: &Path,
) -> Result<(), String> {
    let err = |what: &'static str| {
        move |e: HResult| format!("shortcut {}: {what}: {e}", path.display())
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let target_w = wide_nul(target.as_os_str()).map_err(err("target"))?;
    let workdir_w = wide_nul(workdir.as_os_str()).map_err(err("working folder"))?;
    let desc_w = wide_nul(OsStr::new(description)).map_err(err("description"))?;
    let args_w = wide_nul(OsStr::new(arguments)).map_err(err("arguments"))?;
    let path_w = wide_nul(path.as_os_str()).map_err(err("save"))?;
    if app_id.contains('\0') {
        return Err(err("app id")(HResult::E_INVALIDARG));
    }
    let _com = CoGuard::init().map_err(err("com"))?;
    let value = PropVariant::from_wide(app_id).map_err(err("app id"))?;
    // SAFETY: COM calls on an IShellLinkW created below; every wide buffer outlives its call and
    // each PropVariant clears itself on drop.
    unsafe {
        let link: ComPtr<IShellLinkW> =
            co_create(&CLSID_SHELL_LINK, CLSCTX_INPROC_SERVER).map_err(err("create"))?;
        (link.vtbl().SetPath)(link.as_raw(), target_w.as_ptr())
            .ok()
            .map_err(err("target"))?;
        (link.vtbl().SetArguments)(link.as_raw(), args_w.as_ptr())
            .ok()
            .map_err(err("arguments"))?;
        (link.vtbl().SetWorkingDirectory)(link.as_raw(), workdir_w.as_ptr())
            .ok()
            .map_err(err("working folder"))?;
        (link.vtbl().SetIconLocation)(link.as_raw(), target_w.as_ptr(), 0)
            .ok()
            .map_err(err("icon"))?;
        (link.vtbl().SetDescription)(link.as_raw(), desc_w.as_ptr())
            .ok()
            .map_err(err("description"))?;
        let store: ComPtr<IPropertyStore> = link.cast().map_err(err("properties"))?;
        (store.vtbl().SetValue)(store.as_raw(), &PKEY_APP_USER_MODEL_ID, value.as_raw_ptr())
            .ok()
            .map_err(err("app id"))?;
        (store.vtbl().Commit)(store.as_raw())
            .ok()
            .map_err(err("app id"))?;
        let file: ComPtr<IPersistFile> = link.cast().map_err(err("file"))?;
        (file.vtbl().Save)(file.as_raw(), path_w.as_ptr(), 1)
            .ok()
            .map_err(err("save"))?;
    }
    Ok(())
}

/// Resolve the real current-user Desktop, including OneDrive/enterprise redirection.
pub fn desktop_folder() -> Result<std::path::PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const GUID, flags: u32, token: isize, path: *mut PWSTR) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(ptr: *const c_void);
    }
    let id = GUID::from_u128(0xb4bfcc3a_db2c_424c_b029_7fe99a87c641);
    let mut raw: PWSTR = ptr::null_mut();
    // SAFETY: valid GUID and writable output pointer, null token means current user.
    let hr = unsafe { SHGetKnownFolderPath(&id, 0, 0, &mut raw) };
    struct Owned(PWSTR);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: shell-allocated buffer belongs to this guard; null is permitted.
            unsafe { CoTaskMemFree(self.0.cast()) };
        }
    }
    let owned = Owned(raw);
    if hr < 0 || owned.0.is_null() {
        return Err(format!("Could not locate the Windows Desktop (HRESULT {hr:#x})."));
    }
    // SAFETY: successful SHGetKnownFolderPath returns a NUL-terminated UTF-16 buffer.
    let path = unsafe {
        let mut n = 0;
        while *owned.0.add(n) != 0 { n += 1; }
        std::ffi::OsString::from_wide(std::slice::from_raw_parts(owned.0, n))
    };
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() || !path.is_dir() {
        return Err("Windows Desktop folder is not an accessible directory.".to_owned());
    }
    Ok(path)
}
