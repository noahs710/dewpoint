#![cfg(target_os = "windows")]
// A deliberately inert native DWM witness: no Dewpoint state, inputs, service or BLE.
// Two tiny owner windows overlap. The foreground Rune window has a clear corner,
// semitransparent center and opaque witness. Pixels are sampled only from their
// overlapping client rectangles while both windows are visible and above other apps.
#[path = "../src/hud_window_options.rs"]
mod hud_window_options;
#[path = "../src/main_window_options.rs"]
mod main_window_options;

use rune::{App, AppSpec, Color, Cx, El, WindowOptions, WindowSpec, el};
use std::{
    ffi::c_void,
    thread,
    time::{Duration, Instant},
};
type Hwnd = isize;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    l: i32,
    t: i32,
    r: i32,
    b: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn GetWindowThreadProcessId(h: Hwnd, id: *mut u32) -> u32;
    fn GetClientRect(h: Hwnd, rect: *mut Rect) -> i32;
    fn ClientToScreen(h: Hwnd, p: *mut Point) -> i32;
    safe fn GetForegroundWindow() -> Hwnd;
    fn WindowFromPoint(p: Point) -> Hwnd;
    fn GetDC(h: Hwnd) -> isize;
    fn ReleaseDC(h: Hwnd, dc: isize) -> i32;
    fn IsWindowVisible(h: Hwnd) -> i32;
    fn SetWindowPos(h: Hwnd, after: Hwnd, x: i32, y: i32, w: i32, hgt: i32, flags: u32) -> i32;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetPixel(dc: isize, x: i32, y: i32) -> u32;
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    safe fn DwmFlush() -> i32;
    fn DwmSetWindowAttribute(h: Hwnd, attr: u32, value: *const c_void, size: u32) -> i32;
}
const BACK: &str = "Dewpoint R4 inert alpha source";
const FRONT: &str = "Dewpoint R4 inert alpha overlay";
const COLORS: [[u8; 3]; 2] = [[24, 165, 46], [190, 26, 148]];
fn c(rgb: [u8; 3], a: u8) -> Color {
    Color::srgba_u8(rgb[0], rgb[1], rgb[2], a)
}
fn back_view(i: &usize, _: &mut Cx<usize>) -> El {
    el().w_full().h_full().fill(c(COLORS[*i], 255))
}
fn front_view(_: &(), _: &mut Cx<()>) -> El {
    el().w_full()
        .h_full()
        .fill(Color::TRANSPARENT)
        .child(
            el().absolute(40., 20.)
                .size(80., 60.)
                .fill(c([240, 240, 240], 128)),
        )
        .child(
            el().absolute(140., 20.)
                .size(55., 60.)
                .fill(c([245, 210, 20], 255)),
        )
}
fn own_window(title: &str) -> Option<Hwnd> {
    let title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut pid = 0;
    // SAFETY: pointers refer to valid local values and only current-PID windows are returned.
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if h == 0
            || GetWindowThreadProcessId(h, &mut pid) == 0
            || pid != std::process::id()
            || IsWindowVisible(h) == 0
        {
            None
        } else {
            Some(h)
        }
    }
}
fn client(h: Hwnd) -> Option<Rect> {
    let mut r = Rect::default();
    let mut p = Point { x: 0, y: 0 };
    // SAFETY: callers use freshly located current-process HWND.
    unsafe {
        if GetClientRect(h, &mut r) == 0 || ClientToScreen(h, &mut p) == 0 {
            return None;
        }
    }
    Some(Rect {
        l: p.x,
        t: p.y,
        r: p.x + r.r,
        b: p.y + r.b,
    })
}
fn contains(r: Rect, p: Point) -> bool {
    p.x >= r.l && p.x < r.r && p.y >= r.t && p.y < r.b
}
fn pixel(p: Point) -> Option<[u8; 3]> {
    // SAFETY: read/release one desktop DC. Caller already proved points belong to both owned windows.
    unsafe {
        let dc = GetDC(0);
        if dc == 0 {
            return None;
        }
        let col = GetPixel(dc, p.x, p.y);
        ReleaseDC(0, dc);
        if col == u32::MAX {
            None
        } else {
            Some([col as u8, (col >> 8) as u8, (col >> 16) as u8])
        }
    }
}
fn sample() -> Option<[[u8; 3]; 7]> {
    let (back, front) = (own_window(BACK)?, own_window(FRONT)?);
    let (b, f) = (client(back)?, client(front)?);
    // Within exact overlap at normalized positions (independent of monitor DPI).
    let width = f.r - f.l;
    let height = f.b - f.t;
    if width < 180 || height < 85 {
        return None;
    }
    let interior = [(0.08, 0.50), (0.36, 0.50), (0.76, 0.50)].map(|(x, y)| Point {
        x: f.l + (width as f32 * x) as i32,
        y: f.t + (height as f32 * y) as i32,
    });
    let points = [
        interior[0],
        interior[1],
        interior[2],
        Point {
            x: f.l + width / 2,
            y: f.t,
        },
        Point {
            x: f.l + width / 2,
            y: f.b - 1,
        },
        Point {
            x: f.l,
            y: f.t + height / 2,
        },
        Point {
            x: f.r - 1,
            y: f.t + height / 2,
        },
    ];
    if !points.iter().all(|&p| contains(b, p) && contains(f, p)) {
        return None;
    }
    // SAFETY: WindowFromPoint accepts coordinates by value; reject unrelated windows before sampling.
    if !points
        .iter()
        .all(|&p| matches!(unsafe{WindowFromPoint(p)},h if h==back || h==front))
    {
        return None;
    }
    DwmFlush();
    Some([
        pixel(points[0])?,
        pixel(points[1])?,
        pixel(points[2])?,
        pixel(points[3])?,
        pixel(points[4])?,
        pixel(points[5])?,
        pixel(points[6])?,
    ])
}
fn diff(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(y) as u32)
        .sum()
}
static OUTCOME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
fn main() {
    let foreground = GetForegroundWindow();
    let use_main = std::env::var_os("DEWPOINT_ALPHA_WITNESS_MAIN").is_some();
    rune::run_windows(move |displays| {
        let Some(d) = displays
            .iter()
            .find(|d| d.primary)
            .or_else(|| displays.first())
        else {
            eprintln!("NO DISPLAY");
            return Vec::<rune::AnyWindowSpec>::new();
        };
        let ((x, y), (w, h)) = d.work_area();
        let logical = (220., 100.);
        let scale = d.scale;
        let px = (logical.0 as f64 * scale).round() as i32;
        let py = (logical.1 as f64 * scale).round() as i32;
        let origin = (
            x + (w as i32 - px - 20).max(0),
            y + (h as i32 - py - 20).max(0),
        );
        let limits = |opts: WindowOptions| {
            opts.position(origin)
                .min_size(logical)
                .max_size(logical)
                .always_on_top(true)
                .windows(|win| win.no_activate(true).tool_window(true))
        };
        let back = App::new(AppSpec::new(BACK, logical, || 0usize, back_view)).args(vec![]);
        let front = App::new(AppSpec::new(FRONT, logical, || (), front_view)).args(vec![]);
        let bh = back.handle();
        let fh = front.handle();
        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(12);
            while Instant::now() < deadline
                && (own_window(BACK).is_none() || own_window(FRONT).is_none())
            {
                thread::sleep(Duration::from_millis(100));
            }
            let result = (|| {
                let f = own_window(FRONT)?;
                // SAFETY: verified same-process HWND; only own window Z-order changed;
                // NOSIZE|NOMOVE|NOACTIVATE keeps geometry and user's focus.
                if unsafe { SetWindowPos(f, -1, 0, 0, 0, 0, 0x1 | 0x2 | 0x10) } == 0 {
                    return None;
                }
                thread::sleep(Duration::from_millis(400));
                let wait_for = |target: [u8; 3]| -> Option<_> {
                    let end = Instant::now() + Duration::from_secs(4);
                    while Instant::now() < end {
                        if let Some(s) = sample()
                            && diff(s[0], target) < 30
                            && diff(s[2], [245, 210, 20]) < 30
                        {
                            return Some(s);
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                    sample()
                };
                let a = wait_for(COLORS[0])?;
                bh.update(|i, _| *i = 1);
                let b = wait_for(COLORS[1])?;
                let focus_preserved = GetForegroundWindow() == foreground;
                let clear = diff(a[0], COLORS[0]) < 30 && diff(b[0], COLORS[1]) < 30;
                let alpha = diff(a[1], b[1]) > 20
                    && diff(a[1], a[0]) > 60
                    && diff(b[1], b[0]) > 60
                    && diff(a[1], [240, 240, 240]) > 20
                    && diff(b[1], [240, 240, 240]) > 20;
                let opaque = diff(a[2], [245, 210, 20]) < 30 && diff(b[2], [245, 210, 20]) < 30;
                let edge_clear = a[3..].iter().all(|&c| diff(c, COLORS[0]) < 30)
                    && b[3..].iter().all(|&c| diff(c, COLORS[1]) < 30);
                // After untouched compositor samples, repeat the same SDK setter on our owned HWND
                // to establish support without conflating a getter that rejects this write-only attribute.
                let border_none: u32 = 0xffff_fffe;
                // SAFETY: current-process HWND, aligned initialized COLORREF sentinel, exact 4-byte length.
                let setter =
                    unsafe { DwmSetWindowAttribute(f, 34, (&border_none as *const u32).cast(), 4) };
                let border = edge_clear && setter == 0;
                println!(
                    "a={a:?} b={b:?} clear={clear} blended={alpha} opaque={opaque} edge_clear={edge_clear} border_set_hresult={setter:#x} border_none={border} focus_preserved={focus_preserved}"
                );
                Some(clear && alpha && opaque && border && focus_preserved)
            })();
            println!("NATIVE_DWM_RESULT={result:?}");
            OUTCOME.store(
                if result == Some(true) { 1 } else { 2 },
                std::sync::atomic::Ordering::Release,
            );
            fh.quit();
        });
        vec![
            WindowSpec::from_app("back", back)
                .options(limits(main_window_options::main_options(
                    main_window_options::WindowAlpha::OpaquePreview,
                )))
                .into(),
            WindowSpec::from_app("front", front)
                .options(limits(if use_main {
                    main_window_options::main_options(main_window_options::WindowAlpha::NativeAlpha)
                } else {
                    hud_window_options::hud_window_options_with_alpha(true)
                }))
                .into(),
        ]
    });
    if OUTCOME.load(std::sync::atomic::Ordering::Acquire) != 1 {
        std::process::exit(1);
    }
}
