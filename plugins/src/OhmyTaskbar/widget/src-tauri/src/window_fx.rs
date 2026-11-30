//! Window styling, position and visible region (spec 5.1).
//! The window is created once at EXPANDED size and never resized; `SetWindowRgn` decides what is
//! visible and clickable. No DWM backdrop/corner/frame calls, no subclassing. Knows nothing about the protocol.
//!
//! Styles: tauri.conf.json owns NOACTIVATE (`focusable:false`) and the initial TOPMOST (`alwaysOnTop`;
//! taskbar.rs keeps it up afterwards, `apply` never touches the z-order); `init` adds only WS_EX_TOOLWINDOW.
//! `noRedirectionBitmap` is there because a region turns DWM's frame off, and DefWindowProc then paints a
//! caption (title bar + close box) on WM_NCACTIVATE, even without WS_CAPTION or with WS_POPUP; without the bitmap it has nowhere to go.
//! Show/hide is raw `SetWindowPos` with SWP_SHOWWINDOW/SWP_HIDEWINDOW (+NOACTIVATE),
//! never tauri's `window.show()/hide()`: tao rewrites GWL_EXSTYLE there and drops TOOLWINDOW.
//! Single writer: only lib.rs's main-thread `refresh` calls `apply`.

use tauri::WebviewWindow;
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn},
    UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WS_EX_TOOLWINDOW,
    },
};

use crate::taskbar::{px, Display, Presence, COLLAPSED_H};

pub const EXPANDED_W: i32 = 330;
pub const EXPANDED_H: i32 = 124;

/// Only meaningful while presence != Hidden. UI -> `set_mode` command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WidgetMode {
    Collapsed,
    Expanded,
}

#[derive(Debug, thiserror::Error)]
pub enum FxError {
    #[error("{call} failed: {source}")]
    Win32 { call: &'static str, source: windows::core::Error },
    #[error("no window handle: {0}")]
    Hwnd(#[from] tauri::Error),
}

fn fail(call: &'static str) -> impl FnOnce(windows::core::Error) -> FxError {
    move |source| FxError::Win32 { call, source }
}

fn hwnd_of(window: &WebviewWindow) -> Result<HWND, FxError> {
    Ok(window.hwnd()?)
}

/// Once, at startup: add WS_EX_TOOLWINDOW.
pub fn init(window: &WebviewWindow) -> Result<(), FxError> {
    let h = hwnd_of(window)?;
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW.0 as isize);
        SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED)
            .map_err(fail("SetWindowPos(init)"))
    }
}

/// Idempotent; main thread only. Presence Hidden or anchor None -> SWP_HIDEWINDOW. Otherwise move the
/// window so its bottom-right matches the anchor (window is always EXPANDED size, via `px`),
/// SWP_SHOWWINDOW|SWP_NOACTIVATE, and set the region:
///   Collapsed -> bottom-right `fit.width()` x COLLAPSED_H (logical, via `px`)
///   Expanded  -> whole window
/// On error: return FxError; caller logs, the region stays as it was.
pub fn apply(window: &WebviewWindow, mode: WidgetMode, display: &Display) -> Result<(), FxError> {
    let h = hwnd_of(window)?;
    let shown = match (display.presence, display.anchor) {
        (Presence::Live { fit } | Presence::NotConnected { fit }, Some(a)) => Some((fit, a)),
        _ => None,
    };
    let Some((fit, a)) = shown else {
        return unsafe {
            SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW)
                .map_err(fail("SetWindowPos(hide)"))
        };
    };
    let (w, hh) = (px(a.dpi_scale, EXPANDED_W), px(a.dpi_scale, EXPANDED_H));
    unsafe {
        // region first, so a window that was hidden never shows at the wrong size
        let rgn = match mode {
            WidgetMode::Expanded => CreateRectRgn(0, 0, w, hh),
            WidgetMode::Collapsed => {
                CreateRectRgn(w - px(a.dpi_scale, fit.width()), hh - px(a.dpi_scale, COLLAPSED_H), w, hh)
            }
        };
        if SetWindowRgn(h, Some(rgn), true) == 0 {
            let _ = DeleteObject(rgn.into());
            return Err(FxError::Win32 { call: "SetWindowRgn", source: windows::core::Error::from_thread() });
        }
        // the z-order (topmost) is taskbar.rs's to keep
        SetWindowPos(h, None, a.right - w, a.bottom - hh, w, hh, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW)
            .map_err(fail("SetWindowPos(show)"))
    }
}
