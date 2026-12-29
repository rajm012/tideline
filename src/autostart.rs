//! "Start with Windows", through the per-user Run key (no admin rights needed).
use windows::core::*;
use windows::Win32::System::Registry::*;

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Task Manager records that the user switched a startup app off.
const APPROVED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("Tideline");

fn command() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len))
    };
    (r.0 == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
}

pub fn enabled() -> bool {
    let mut state = [0u8; 64];
    let mut len = state.len() as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, APPROVED, NAME, RRF_RT_REG_BINARY, None, Some(state.as_mut_ptr() as _), Some(&mut len))
    };
    let switched_off = r.0 == 0 && state[0] & 1 == 1;
    command().is_some() && !switched_off
}

pub fn set(on: bool) -> bool {
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return false };
            let v = HSTRING::from(format!("\"{}\" --tray", exe.display()));
            let r = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(v.as_ptr() as _), (v.len() as u32 + 1) * 2);
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME);
            r.0 == 0
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME).0 == 0
        }
    }
}

/// If the program was moved, point an enabled entry at its new place.
pub fn repair() {
    let gone = command().is_some_and(|c| {
        c.split('"').nth(1).is_some_and(|p| !std::path::Path::new(p).exists())
    });
    if gone && enabled() {
        set(true);
    }
}
