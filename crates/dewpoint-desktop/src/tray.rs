//! System tray icon, context menu and Win32 message pump.
//!
//! `spawn` starts a dedicated "dewpoint-tray" thread that owns the tray icon
//! (tray-icon types are thread-bound) and pumps its Win32 messages. Events
//! are forwarded to the caller through a std mpsc channel.

#![allow(dead_code)]

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tray_icon::menu::{Menu, MenuEvent, MenuEventHandler, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

const ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");
const ICON_SIZE: u32 = 32;
const DEFAULT_TOOLTIP: &str = "Dewpoint";
const READY_TIMEOUT: Duration = Duration::from_secs(5);

const MENU_OPEN: &str = "dewpoint.tray.open";
const MENU_TOGGLE_HUD: &str = "dewpoint.tray.toggle-hud";
const MENU_QUIT: &str = "dewpoint.tray.quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    ToggleHud,
    Quit,
}

/// Keeps the tray icon alive; dropping it removes the icon and stops the tray thread.
pub struct TrayHandle {
    thread_id: u32,
    tooltip_tx: Sender<String>,
}

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<TrayHandle>();
};

impl TrayHandle {
    /// Best-effort tooltip update, applied on the tray thread.
    pub fn set_tooltip(&self, text: &str) {
        if self.thread_id == 0 {
            return;
        }
        if self.tooltip_tx.send(text.to_owned()).is_ok() {
            unsafe {
                win::PostThreadMessageW(self.thread_id, win::WM_APP_TOOLTIP, 0, 0);
            }
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                win::PostThreadMessageW(self.thread_id, win::WM_QUIT, 0, 0);
            }
        }
    }
}

/// Spawns the tray icon on its own thread with its own Win32 message pump.
///
/// Returns a handle (keep it alive for the app lifetime) and a receiver that
/// the caller polls for tray and menu events. `spawn` must be called at most
/// once per process: the tray-icon event handler is a process-wide one-shot.
pub fn spawn() -> Result<(TrayHandle, Receiver<TrayEvent>), String> {
    let (rgba, width, height) = load_icon_rgba()?;
    let (event_tx, event_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let (tooltip_tx, tooltip_rx) = mpsc::channel::<String>();

    thread::Builder::new()
        .name("dewpoint-tray".into())
        .spawn(move || tray_thread(rgba, width, height, event_tx, tooltip_rx, ready_tx))
        .map_err(|e| format!("spawn tray thread: {e}"))?;

    match ready_rx.recv_timeout(READY_TIMEOUT) {
        Ok(Ok(thread_id)) => Ok((TrayHandle { thread_id, tooltip_tx }, event_rx)),
        Ok(Err(e)) => Err(e),
        Err(mpsc::RecvTimeoutError::Timeout) => Err("tray icon not ready in time".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("tray thread exited before ready".into()),
    }
}

fn load_icon_rgba() -> Result<(Vec<u8>, u32, u32), String> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
        .map_err(|e| format!("decode tray icon: {e}"))?
        .to_rgba8();
    let img = if img.dimensions() == (ICON_SIZE, ICON_SIZE) {
        img
    } else {
        image::imageops::resize(&img, ICON_SIZE, ICON_SIZE, image::imageops::FilterType::Lanczos3)
    };
    let (width, height) = img.dimensions();
    Ok((img.into_raw(), width, height))
}

fn tray_thread(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    event_tx: Sender<TrayEvent>,
    tooltip_rx: Receiver<String>,
    ready_tx: Sender<Result<u32, String>>,
) {
    let icon = match tray_icon::Icon::from_rgba(rgba, width, height) {
        Ok(icon) => icon,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("create tray icon: {e}")));
            return;
        }
    };

    let menu = Menu::new();
    let open_item = MenuItem::with_id(MENU_OPEN, "Open Dewpoint", true, None);
    let hud_item = MenuItem::with_id(MENU_TOGGLE_HUD, "Toggle HUD", true, None);
    let separator = PredefinedMenuItem::separator();
    let quit_item = MenuItem::with_id(MENU_QUIT, "Quit Dewpoint", true, None);
    if let Err(e) = menu.append_items(&[&open_item, &hud_item, &separator, &quit_item]) {
        let _ = ready_tx.send(Err(format!("build tray menu: {e}")));
        return;
    }

    // Left click is reserved for showing the window; the menu opens on right click.
    let tray = match TrayIconBuilder::new()
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_tooltip(DEFAULT_TOOLTIP)
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true)
        .build()
    {
        Ok(tray) => tray,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("create tray icon: {e}")));
            return;
        }
    };

    // Process-wide handlers, installed only after the icon exists so a failed
    // spawn does not consume the one-shot TrayIconEvent handler slot.
    let click_tx = event_tx.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = click_tx.send(TrayEvent::Show);
        }
    }));
    let menu_tx = event_tx;
    let menu_handler: MenuEventHandler = Arc::new(move |event: MenuEvent| {
        let ev = match event.id.0.as_str() {
            MENU_OPEN => TrayEvent::Show,
            MENU_TOGGLE_HUD => TrayEvent::ToggleHud,
            MENU_QUIT => TrayEvent::Quit,
            _ => return,
        };
        let _ = menu_tx.send(ev);
    });
    MenuEvent::set_event_handler(Some(menu_handler));

    let thread_id = unsafe { win::GetCurrentThreadId() };
    if ready_tx.send(Ok(thread_id)).is_err() {
        return;
    }

    let mut msg = win::Msg::default();
    loop {
        let ret = unsafe { win::GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret <= 0 {
            break; // 0 = WM_QUIT, -1 = error
        }
        if msg.message == win::WM_APP_TOOLTIP {
            let mut latest = None;
            while let Ok(text) = tooltip_rx.try_recv() {
                latest = Some(text);
            }
            if let Some(text) = latest {
                let _ = tray.set_tooltip(Some(text));
            }
            continue;
        }
        unsafe {
            win::TranslateMessage(&msg);
            win::DispatchMessageW(&msg);
        }
    }

    // Removes the icon and destroys the hidden tray window.
    drop(tray);
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;

    pub type Hwnd = *mut c_void;
    pub type Wparam = usize;
    pub type Lparam = isize;
    pub type Lresult = isize;

    pub const WM_QUIT: u32 = 0x0012;
    /// WM_APP + 1: thread message that asks the pump to apply pending tooltip text.
    pub const WM_APP_TOOLTIP: u32 = 0x8000 + 1;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    pub struct Msg {
        pub hwnd: Hwnd,
        pub message: u32,
        pub wparam: Wparam,
        pub lparam: Lparam,
        pub time: u32,
        pub pt: Point,
        pub lprivate: u32,
    }

    impl Default for Msg {
        fn default() -> Self {
            Self {
                hwnd: std::ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                pt: Point::default(),
                lprivate: 0,
            }
        }
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn GetMessageW(lpmsg: *mut Msg, hwnd: Hwnd, wmsgfiltermin: u32, wmsgfiltermax: u32) -> i32;
        pub fn TranslateMessage(lpmsg: *const Msg) -> i32;
        pub fn DispatchMessageW(lpmsg: *const Msg) -> Lresult;
        pub fn PostThreadMessageW(idthread: u32, msg: u32, wparam: Wparam, lparam: Lparam) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentThreadId() -> u32;
    }
}
