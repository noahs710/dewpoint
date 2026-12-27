//! Dependency-free screen sight: GDI capture of the primary monitor to a 24-bit BMP
//! (optionally downscaled) and foreground window title/process lookup.

use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveWindow {
    pub title: String,
    pub process: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureInfo {
    pub width: u32,
    pub height: u32,
    pub screen_width: u32,
    pub screen_height: u32,
    pub active: Option<ActiveWindow>,
}

pub fn write_blank_bmp(path: &Path, width: u32, height: u32) -> std::io::Result<()> {
    let width = width.max(1);
    let height = height.max(1);
    let stride = ((width as usize * 3 + 3) & !3) as usize;
    let image_size = stride * height as usize;
    let mut out = Vec::with_capacity(54 + image_size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image_size) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.resize(54 + image_size, 255);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, out)
}

#[cfg(windows)]
mod imp {
    use super::{ActiveWindow, CaptureInfo};
    use std::ffi::c_void;
    use std::path::Path;

    type Hwnd = *mut c_void;
    type Hdc = *mut c_void;
    type Hgdiobj = *mut c_void;
    type Handle = *mut c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: Hwnd) -> Hdc;
        fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, max: i32) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetDeviceCaps(hdc: Hdc, index: i32) -> i32;
        fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
        fn CreateDIBSection(hdc: Hdc, bmi: *const BitmapInfo, usage: u32, bits: *mut *mut c_void, section: Handle, offset: u32) -> Handle;
        fn SelectObject(hdc: Hdc, obj: Hgdiobj) -> Hgdiobj;
        fn StretchBlt(dst: Hdc, x: i32, y: i32, w: i32, h: i32, src: Hdc, sx: i32, sy: i32, sw: i32, sh: i32, rop: u32) -> i32;
        fn SetStretchBltMode(hdc: Hdc, mode: i32) -> i32;
        fn SetBrushOrgEx(hdc: Hdc, x: i32, y: i32, prev: *mut c_void) -> i32;
        fn DeleteObject(obj: Hgdiobj) -> i32;
        fn DeleteDC(hdc: Hdc) -> i32;
        fn GdiFlush() -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn QueryFullProcessImageNameW(process: Handle, flags: u32, name: *mut u16, size: *mut u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    const HORZRES: i32 = 8;
    const VERTRES: i32 = 10;
    const DIB_RGB_COLORS: u32 = 0;
    const HALFTONE: i32 = 4;
    const SRCCOPY: u32 = 0x00CC_0020;
    const CAPTUREBLT: u32 = 0x4000_0000;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    pub fn primary_screen_size() -> Result<(u32, u32), String> {
        // SAFETY: GetDC(null) returns the screen DC; GetDeviceCaps only reads its caps and the DC is released.
        unsafe {
            let hdc = GetDC(std::ptr::null_mut());
            if hdc.is_null() {
                return Err("could not open the screen device context".to_owned());
            }
            let w = GetDeviceCaps(hdc, HORZRES);
            let h = GetDeviceCaps(hdc, VERTRES);
            ReleaseDC(std::ptr::null_mut(), hdc);
            if w <= 0 || h <= 0 {
                return Err("the primary display reported an invalid size".to_owned());
            }
            Ok((w as u32, h as u32))
        }
    }

    pub fn active_window() -> Option<ActiveWindow> {
        // SAFETY: every pointer refers to a live stack buffer sized for its API call; handles are closed.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let title_len = GetWindowTextLengthW(hwnd).max(0) as usize;
            let mut title_buf = vec![0u16; title_len + 2];
            let copied = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            let title = String::from_utf16_lossy(&title_buf[..copied.max(0) as usize]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut process = String::new();
            if pid != 0 {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !handle.is_null() {
                    let mut path_buf = vec![0u16; 1024];
                    let mut len = path_buf.len() as u32;
                    if QueryFullProcessImageNameW(handle, 0, path_buf.as_mut_ptr(), &mut len) != 0 {
                        let full = String::from_utf16_lossy(&path_buf[..len as usize]);
                        process = Path::new(&full)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase())
                            .unwrap_or_default();
                    }
                    CloseHandle(handle);
                }
            }
            Some(ActiveWindow { title, process })
        }
    }

    pub fn capture_screen_bmp(path: &Path, max_width: u32) -> Result<CaptureInfo, String> {
        let (src_w, src_h) = primary_screen_size()?;
        let target_w = src_w.min(max_width.max(64));
        let target_h = (((src_h as u64 * target_w as u64) + (src_w as u64 / 2)) / src_w as u64).max(1) as u32;
        let stride = ((target_w as usize * 3 + 3) & !3) as usize;
        let image_size = stride.checked_mul(target_h as usize).ok_or("screen image too large")?;
        let bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: 40,
                bi_width: target_w as i32,
                bi_height: target_h as i32,
                bi_planes: 1,
                bi_bit_count: 24,
                bi_compression: 0,
                bi_size_image: image_size as u32,
                bi_x_pels_per_meter: 2835,
                bi_y_pels_per_meter: 2835,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        // SAFETY: GDI handles are created from the screen DC, selected into one memory DC, and released before return.
        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("could not open the screen device context".to_owned());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err("could not create a capture device context".to_owned());
            }
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(mem_dc);
                ReleaseDC(std::ptr::null_mut(), screen_dc);
                return Err("could not allocate the capture bitmap".to_owned());
            }
            let old = SelectObject(mem_dc, bitmap);
            SetStretchBltMode(mem_dc, HALFTONE);
            SetBrushOrgEx(mem_dc, 0, 0, std::ptr::null_mut());
            let ok = StretchBlt(
                mem_dc, 0, 0, target_w as i32, target_h as i32,
                screen_dc, 0, 0, src_w as i32, src_h as i32,
                SRCCOPY | CAPTUREBLT,
            );
            GdiFlush();
            let pixels = if ok != 0 {
                Some(std::slice::from_raw_parts(bits as *const u8, image_size).to_vec())
            } else {
                None
            };
            SelectObject(mem_dc, old);
            DeleteObject(bitmap);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            let pixels = pixels.ok_or("StretchBlt failed while capturing the screen")?;
            let mut out = Vec::with_capacity(54 + pixels.len());
            out.extend_from_slice(b"BM");
            out.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&54u32.to_le_bytes());
            out.extend_from_slice(&40u32.to_le_bytes());
            out.extend_from_slice(&(target_w as i32).to_le_bytes());
            out.extend_from_slice(&(target_h as i32).to_le_bytes());
            out.extend_from_slice(&1u16.to_le_bytes());
            out.extend_from_slice(&24u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
            out.extend_from_slice(&2835i32.to_le_bytes());
            out.extend_from_slice(&2835i32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&pixels);
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
            }
            std::fs::write(path, out).map_err(|e| format!("writing {}: {e}", path.display()))?;
        }
        Ok(CaptureInfo {
            width: target_w,
            height: target_h,
            screen_width: src_w,
            screen_height: src_h,
            active: active_window(),
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{ActiveWindow, CaptureInfo};
    use std::path::Path;

    pub fn primary_screen_size() -> Result<(u32, u32), String> {
        Err("screen capture is only supported on Windows".to_owned())
    }

    pub fn active_window() -> Option<ActiveWindow> {
        None
    }

    pub fn capture_screen_bmp(_path: &Path, _max_width: u32) -> Result<CaptureInfo, String> {
        Err("screen capture is only supported on Windows".to_owned())
    }
}

pub fn primary_screen_size() -> Result<(u32, u32), String> {
    imp::primary_screen_size()
}

pub fn active_window() -> Option<ActiveWindow> {
    imp::active_window()
}

pub fn capture_screen_bmp(path: &Path, max_width: u32) -> Result<CaptureInfo, String> {
    imp::capture_screen_bmp(path, max_width)
}

pub fn capture_context(dir: &Path, max_width: u32) -> Result<(std::path::PathBuf, CaptureInfo), String> {
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| format!("creating {}: {e}", tmp.display()))?;
    let path = tmp.join(format!("screen-{}.bmp", std::process::id()));
    let info = capture_screen_bmp(&path, max_width)?;
    Ok((path, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_bmp_is_a_valid_24_bit_bmp() {
        let path = std::env::temp_dir().join(format!("dewpoint-ai-blank-test-{}.bmp", std::process::id()));
        write_blank_bmp(&path, 64, 48).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..2], b"BM");
        assert_eq!(u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize, bytes.len());
        assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()), 54);
        assert_eq!(i32::from_le_bytes(bytes[18..22].try_into().unwrap()), 64);
        assert_eq!(i32::from_le_bytes(bytes[22..26].try_into().unwrap()), 48);
        assert_eq!(u16::from_le_bytes(bytes[28..30].try_into().unwrap()), 24);
        let _ = std::fs::remove_file(&path);
    }
}
