//! Taskbar light/dark (spec 5.1): HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize,
//! value `SystemUsesLightTheme`. The UI only switches CSS variables.

use std::ffi::c_void;

use windows::{
    core::w,
    Win32::System::Registry::{
        RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_NOTIFY,
        REG_NOTIFY_CHANGE_LAST_SET, RRF_RT_REG_DWORD,
    },
};

const SUBKEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// A missing value counts as dark.
pub fn is_light() -> bool {
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SUBKEY,
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    r.is_ok() && data != 0
}

/// Spawns a thread blocking on RegNotifyChangeKeyValue; calls `on_change(is_light())` on every change under the key.
pub fn watch(on_change: impl Fn(bool) + Send + 'static) {
    std::thread::spawn(move || {
        let mut key = HKEY::default();
        if let Err(e) = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, SUBKEY, None, KEY_NOTIFY, &mut key).ok() } {
            log::error!("theme: cannot open Personalize key: {e}");
            return;
        }
        loop {
            if let Err(e) = unsafe { RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).ok() } {
                log::error!("theme: RegNotifyChangeKeyValue failed: {e}");
                return;
            }
            on_change(is_light());
        }
    });
}
