//! Bar background effect: acrylic (accent policy, with a color tint) or DWM's built-in Mica.

use std::ffi::c_void;

use windows::core::{s, w, BOOL};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWINDOWATTRIBUTE,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;

use crate::config::Rgb;
use crate::theme::{BarLook, Material};

const ACCENT_DISABLED: i32 = 0;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;
const WCA_ACCENT_POLICY: i32 = 19;

#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    gradient: u32,
    animation: i32,
}

#[repr(C)]
struct CompositionAttribute {
    attribute: i32,
    data: *mut c_void,
    size: usize,
}

pub fn apply(hwnd: HWND, look: &BarLook, rounded: bool) {
    let mica = look.material == Material::Mica;
    // Acrylic through DWMSBT turns into a flat color while the window is inactive (the bar is never active),
    // so acrylic uses the accent policy.
    match look.material {
        Material::Acrylic(tint, alpha) => {
            accent(hwnd, ACCENT_ENABLE_ACRYLICBLURBEHIND, abgr(tint, alpha))
        }
        _ => accent(hwnd, ACCENT_DISABLED, 0),
    }
    let sheet = if mica { -1 } else { 0 };
    let margins = MARGINS {
        cxLeftWidth: sheet,
        cxRightWidth: sheet,
        cyTopHeight: sheet,
        cyBottomHeight: sheet,
    };
    // SAFETY: hwnd is ours; the structs live for the duration of the calls.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
    set(
        hwnd,
        DWMWA_SYSTEMBACKDROP_TYPE,
        &if mica { DWMSBT_MAINWINDOW } else { DWMSBT_NONE },
    );
    set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &BOOL::from(look.dark));
    set(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        },
    );
}

/// Attributes unknown to this Windows version are ignored.
fn set<T>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) {
    // SAFETY: the size passed equals the size of `value`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            value as *const T as *const c_void,
            size_of::<T>() as u32,
        );
    }
}

/// SetWindowCompositionAttribute is undocumented, so it is looked up at runtime.
fn accent(hwnd: HWND, state: i32, gradient: u32) {
    type SetAttribute = unsafe extern "system" fn(HWND, *mut CompositionAttribute) -> BOOL;
    let mut policy = AccentPolicy {
        state,
        // flags 0: acrylic stays live (follows what is behind). With flags 2 DWM freezes the acrylic into a
        // flat color (measured: 48 over backgrounds of 40, 128 and 220).
        flags: 0,
        gradient,
        animation: 0,
    };
    let mut data = CompositionAttribute {
        attribute: WCA_ACCENT_POLICY,
        data: &mut policy as *mut _ as *mut c_void,
        size: size_of::<AccentPolicy>(),
    };
    // SAFETY: the signature matches the user32 function; the pointers live for the duration of the call.
    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else {
            return;
        };
        let Some(proc) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return;
        };
        let set_attribute: SetAttribute = std::mem::transmute(proc);
        let _ = set_attribute(hwnd, &mut data);
    }
}

/// Accent gradient format: 0xAABBGGRR. Alpha 0 turns acrylic off, so the minimum is 1.
fn abgr(color: Rgb, opacity: f32) -> u32 {
    let a = ((opacity.clamp(0.0, 1.0) * 255.0).round() as u32).max(1);
    a << 24 | (color.2 as u32) << 16 | (color.1 as u32) << 8 | color.0 as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(abgr(Rgb(0x11, 0x22, 0x33), 1.0), 0xFF33_2211);
        assert_eq!(abgr(Rgb(0, 0, 0), 0.0), 0x0100_0000);
    }
}
