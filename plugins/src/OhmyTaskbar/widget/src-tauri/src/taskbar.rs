//! Taskbar geometry, topmost upkeep, fullscreen detection and the `Presence` decision (spec 5.1, 5.5).
//! Does not know the protocol: it only sees the link's connected flag (a watch value) to decide Live vs NotConnected.
//! Imports nothing from window_fx. Primary monitor only (spec 2): Shell_TrayWnd is the primary taskbar.

use std::{
    ffi::c_void,
    sync::OnceLock,
    thread::Thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use tokio::sync::watch;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY},
        },
        System::{
            Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
            },
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, SetWinEventHook, TreeScope_Descendants, HWINEVENTHOOK,
            },
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                FindWindowExW, FindWindowW, GetClassNameW, GetDesktopWindow, GetTopWindow, GetWindow,
                GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, SetWindowPos, EVENT_SYSTEM_FOREGROUND,
                GWL_EXSTYLE, GW_HWNDNEXT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                WINEVENT_OUTOFCONTEXT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
};

const POLL: Duration = Duration::from_secs(1);
/// cloudmusic.exe running but plugin not connected for this long -> NotConnected
const NOT_CONNECTED_GRACE: Duration = Duration::from_secs(15);
/// logical px between the widget and the tray's left edge; also the margin in the Fit rule
const GAP: i32 = 8;
/// logical px sizes of the collapsed widget (window_fx sizes its region from `Fit::width`)
const FULL_W: i32 = 236;
const COVER_W: i32 = 40;
pub const COLLAPSED_H: i32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    Full,
    CoverOnly,
}

impl Fit {
    /// Logical width of the collapsed region.
    pub fn width(self) -> i32 {
        match self {
            Fit::Full => FULL_W,
            Fit::CoverOnly => COVER_W,
        }
    }
}

/// Struct variants (not tuples) so serde's `tag = "type"` can serialize them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Presence {
    Hidden,
    NotConnected { fit: Fit },
    Live { fit: Fit },
}

/// Physical px, except `dpi_scale`. `right`/`bottom` are the widget's collapsed bottom-right corner:
/// right = tray left - px(GAP), bottom = vertically centred (COLLAPSED_H) in the taskbar.
/// `available_width` = tray left - icon-area right (UIA).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub right: i32,
    pub bottom: i32,
    pub dpi_scale: f64,
    pub available_width: i32,
}

/// The only logical -> physical conversion (rounding) in the crate.
pub fn px(dpi_scale: f64, logical: i32) -> i32 {
    (logical as f64 * dpi_scale).round() as i32
}

/// The poll's output; the single source of "should the widget show, and where".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    pub presence: Presence,
    /// None iff the taskbar/tray/icon area could not be found (then presence is Hidden)
    pub anchor: Option<Anchor>,
}

fn rect_of(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r).ok()? };
    Some(r)
}

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// None = taskbar, tray or icon-area edge not found (an unknown icon edge must never risk covering icons).
/// Called only on the poll thread, which initialises COM as MTA once at its start (UIA must not run on
/// Tauri's STA main thread); no thread is spawned per tick.
fn anchor() -> Option<Anchor> {
    unsafe {
        let tb = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        let tn = FindWindowExW(Some(tb), None, w!("TrayNotifyWnd"), PCWSTR::null()).ok()?;
        let (tbr, tnr) = (rect_of(tb)?, rect_of(tn)?);
        let dpi = GetDpiForWindow(tb);
        if dpi == 0 {
            return None;
        }
        let dpi_scale = dpi as f64 / 96.0;
        let icons_right = icon_area_right(tb)?;
        let height = px(dpi_scale, COLLAPSED_H);
        let top = (tbr.top + tbr.bottom) / 2 - height / 2;
        Some(Anchor {
            right: tnr.left - px(dpi_scale, GAP),
            bottom: top + height,
            dpi_scale,
            available_width: tnr.left - icons_right,
        })
    }
}

/// Walk the z-order from the top and let the first window that counts decide: it covers the whole
/// primary monitor (the desktop window's rect). Skipped, as not counting: invisible, minimized or
/// DWM-cloaked windows, tool windows (the taskbar, this widget), no-activate windows, the immersive
/// shell's XamlExplorerHostIslandWindow, and windows off the primary monitor. Progman/WorkerW on top
/// means the desktop. So fullscreen on the primary monitor counts even with the foreground on another
/// monitor, and fullscreen on a secondary monitor does not.
fn primary_is_fullscreen() -> bool {
    unsafe {
        let Some(primary) = rect_of(GetDesktopWindow()) else { return false };
        let primary_monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut next = GetTopWindow(None);
        while let Ok(h) = next {
            next = GetWindow(h, GW_HWNDNEXT);
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                continue;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if cloaked != 0 || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
                continue;
            }
            let class = class_of(h);
            // CoreWindow: IME candidate, emoji and clipboard panels (fullscreen UWP apps are ApplicationFrameWindow)
            if matches!(class.as_str(), "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow") {
                continue;
            }
            if MonitorFromWindow(h, MONITOR_DEFAULTTONULL) != primary_monitor {
                continue;
            }
            let Some(r) = rect_of(h) else { continue };
            if matches!(class.as_str(), "Progman" | "WorkerW") {
                return false;
            }
            return r.left <= primary.left && r.top <= primary.top && r.right >= primary.right && r.bottom >= primary.bottom;
        }
        false
    }
}

/// SetWindowPos(HWND_TOPMOST, NOMOVE|NOSIZE|NOACTIVATE). `hwnd` is the raw widget HWND (isize keeps it Send).
fn reassert_topmost(hwnd: isize) {
    let h = HWND(hwnd as *mut _);
    if let Err(e) = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) } {
        log::debug!("taskbar: reassert topmost failed: {e}");
    }
}

/// The poll thread, parked between ticks; the foreground hook unparks it for an early re-assert.
static POLL_THREAD: OnceLock<Thread> = OnceLock::new();

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Some(t) = POLL_THREAD.get() {
        t.unpark();
    }
}

/// SetWinEventHook(EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT). The callback only unparks the poll
/// thread, which decides and re-asserts. Call after `spawn_poll`, from the main (message-pumping) thread.
pub fn install_foreground_hook() {
    let hook = unsafe {
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT)
    };
    if hook.0.is_null() {
        log::error!("taskbar: SetWinEventHook failed; relying on the 1 s poll for topmost");
    }
}

/// Starts the poll thread: loop { `park_timeout(POLL)`; anchor, fullscreen, cloudmusic.exe, Fit,
/// connected -> `decide`; then `reassert_topmost` (after the fullscreen check) }.
/// The returned watch is written with `send_if_modified`, so receivers wake only on a real change.
pub fn spawn_poll(connected: watch::Receiver<bool>, hwnd: isize) -> watch::Receiver<Display> {
    let (tx, rx) = watch::channel(Display { presence: Presence::Hidden, anchor: None });
    let thread = std::thread::Builder::new()
        .name("taskbar-poll".into())
        .spawn(move || {
            // MTA, once, for UIA
            if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
                log::error!("taskbar: CoInitializeEx failed: {e}");
            }
            let mut unconnected_since: Option<Instant> = None;
            loop {
                std::thread::park_timeout(POLL);
                let anchor = anchor();
                let fullscreen = primary_is_fullscreen();
                let connected = *connected.borrow();
                if !connected && cloudmusic_running() {
                    unconnected_since.get_or_insert_with(Instant::now);
                } else {
                    unconnected_since = None;
                }
                let presence = decide(anchor.as_ref(), fullscreen, connected, unconnected_since.map(|t| t.elapsed()));
                if presence != Presence::Hidden {
                    reassert_topmost(hwnd);
                }
                let next = Display { presence, anchor };
                tx.send_if_modified(|cur| std::mem::replace(cur, next) != next);
            }
        })
        .expect("spawn taskbar-poll");
    let _ = POLL_THREAD.set(thread.thread().clone());
    rx
}

/// The Presence rule (spec 5.5), in one place. `ncm_since_unconnected` = how long cloudmusic.exe has
/// been running while the link was down (None if not running or linked).
fn decide(anchor: Option<&Anchor>, fullscreen: bool, connected: bool, ncm_since_unconnected: Option<Duration>) -> Presence {
    let Some(anchor) = anchor else { return Presence::Hidden };
    if fullscreen {
        return Presence::Hidden;
    }
    let Some(fit) = fit(anchor) else { return Presence::Hidden };
    if connected {
        return Presence::Live { fit };
    }
    match ncm_since_unconnected {
        Some(d) if d >= NOT_CONNECTED_GRACE => Presence::NotConnected { fit },
        _ => Presence::Hidden,
    }
}

/// Full if available >= px(FULL_W+GAP), CoverOnly if >= px(COVER_W+GAP), else None (-> Hidden).
fn fit(anchor: &Anchor) -> Option<Fit> {
    let s = anchor.dpi_scale;
    if anchor.available_width >= px(s, FULL_W + GAP) {
        Some(Fit::Full)
    } else if anchor.available_width >= px(s, COVER_W + GAP) {
        Some(Fit::CoverOnly)
    } else {
        None
    }
}

/// Right edge of the icon area: the max right over the task buttons and Start/Search/TaskView (UIA, in
/// the taskbar `tb`). An element whose properties cannot be read is skipped.
fn icon_area_right(tb: HWND) -> Option<i32> {
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia.ElementFromHandle(tb).ok()?;
        let all = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition().ok()?).ok()?;
        let mut right: Option<i32> = None;
        for i in 0..all.Length().ok()? {
            let Ok(e) = all.GetElement(i) else { continue };
            let Ok(r) = e.CurrentBoundingRectangle() else { continue };
            if r.right <= r.left {
                continue;
            }
            let class = e.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
            let id = e.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
            if class == "Taskbar.TaskListButtonAutomationPeer"
                || matches!(id.as_str(), "StartButton" | "SearchButton" | "TaskViewButton")
            {
                right = Some(right.map_or(r.right, |m| m.max(r.right)));
            }
        }
        right
    }
}

fn cloudmusic_running() -> bool {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let len = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
            if String::from_utf16_lossy(&pe.szExeFile[..len]).eq_ignore_ascii_case("cloudmusic.exe") {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}
