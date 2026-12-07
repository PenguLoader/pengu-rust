//! Windows' side of the client's look: dark frames, the shadow, and the
//! backdrops behind a transparent page, set through DWM as the C++ core set
//! them. And what DevTools needs of a window: its scale, place and focus.

use std::ffi::c_void;
use std::mem;
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HANDLE, HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMNCRP_ENABLED, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMWA_NCRENDERING_POLICY,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsIconic, RemovePropW, SW_RESTORE, SW_SHOWNORMAL, SWP_DRAWFRAME,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetPropW,
    SetWindowPos, ShowWindow,
};
use windows_sys::core::BOOL;

use crate::os;
use crate::wide::nul_terminated;

/// The dark-mode attribute's number on Windows 10 before 20H1. The C++
/// core used it on every Windows 10 build from 1809 on, and 20 on 11.
const DWMWA_USE_IMMERSIVE_DARK_MODE_1809: i32 = 19;
/// Mica on Windows 11 before 22H2, which had no backdrop types.
const DWMWA_MICA_EFFECT: i32 = 1029;
/// The size of a DWORD, which each attribute here is.
const DWORD_SIZE: u32 = 4;

/// The first build of Windows 10 1809, 11, and 11 22H2's backdrop types.
const BUILD_1809: u32 = 17763;
const BUILD_11: u32 = 22000;
const BUILD_11_BACKDROPS: u32 = 22523;

/// The window property that remembers which backdrop is applied, under the
/// C++ core's name.
const BACKDROP_PROPERTY: &str = "BackdropType";

/// Give `window` a dark frame, or a light one.
pub(crate) fn set_theme(window: HWND, dark: bool) {
    let build = os::version().build;
    if build < BUILD_1809 {
        return;
    }
    let attribute = if build < BUILD_11 {
        DWMWA_USE_IMMERSIVE_DARK_MODE_1809
    } else {
        DWMWA_USE_IMMERSIVE_DARK_MODE
    };
    set_attribute(window, attribute, i32::from(dark));
}

/// Let DWM draw `window`'s frame, which gives it a shadow, and rounded
/// corners on Windows 11.
pub(crate) fn enable_shadow(window: HWND) {
    set_attribute(window, DWMWA_NCRENDERING_POLICY, DWMNCRP_ENABLED);
    extend_frame(window, 1);
    // SAFETY: a window handle, neither moved nor sized.
    unsafe {
        SetWindowPos(
            window,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_DRAWFRAME | SWP_NOACTIVATE,
        )
    };
}

/// A backdrop, numbered as the preload numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backdrop {
    Transparent,
    BlurBehind,
    Acrylic,
    Unified,
    Mica,
}

impl Backdrop {
    pub(crate) fn from_number(number: u32) -> Option<Self> {
        match number {
            0 => Some(Backdrop::Transparent),
            1 => Some(Backdrop::BlurBehind),
            2 => Some(Backdrop::Acrylic),
            3 => Some(Backdrop::Unified),
            4 => Some(Backdrop::Mica),
            _ => None,
        }
    }

    fn number(self) -> u32 {
        match self {
            Backdrop::Transparent => 0,
            Backdrop::BlurBehind => 1,
            Backdrop::Acrylic => 2,
            Backdrop::Unified => 3,
            Backdrop::Mica => 4,
        }
    }
}

/// Put the backdrop numbered `kind` behind `window`, in place of any other.
/// `parameter` is the tint for the accents, as `0xAABBGGRR`, and the
/// backdrop type for Mica on 11 22H2. `decorations` is whether the window
/// has its shadow, which clearing a backdrop leaves as it was.
pub(crate) fn apply_vibrancy(window: HWND, kind: u32, parameter: u32, decorations: bool) {
    clear_vibrancy(window, decorations);
    let Some(backdrop) = Backdrop::from_number(kind) else {
        return;
    };
    let build = os::version().build;
    let applied = match backdrop {
        Backdrop::Transparent => set_accent(window, Accent::TransparentGradient, parameter),
        Backdrop::BlurBehind => set_accent(window, Accent::BlurBehind, parameter),
        Backdrop::Acrylic | Backdrop::Unified => {
            set_accent(window, Accent::AcrylicBlurBehind, parameter)
        }
        Backdrop::Mica if build >= BUILD_11 => {
            let (attribute, value) = if build >= BUILD_11_BACKDROPS {
                // The preload passes the backdrop type, which is small.
                (DWMWA_SYSTEMBACKDROP_TYPE, parameter as i32)
            } else {
                (DWMWA_MICA_EFFECT, DWMSBT_MAINWINDOW)
            };
            extend_frame(window, -1);
            set_attribute(window, attribute, value);
            true
        }
        Backdrop::Mica => false,
    };
    if applied {
        let name = nul_terminated(BACKDROP_PROPERTY);
        // The number is offset by one, as a property of zero reads as none.
        let value = (backdrop.number() + 1) as usize as HANDLE;
        // SAFETY: a window handle and a NUL-terminated name.
        unsafe { SetPropW(window, name.as_ptr(), value) };
    }
}

/// Take away the backdrop `apply_vibrancy` put behind `window`, if any.
/// Mica's frame goes back to the shadow's where `decorations` is on, and to
/// none where it is off, rather than hand back a shadow switched off.
pub(crate) fn clear_vibrancy(window: HWND, decorations: bool) {
    let name = nul_terminated(BACKDROP_PROPERTY);
    // SAFETY: a window handle and a NUL-terminated name.
    let value = unsafe { RemovePropW(window, name.as_ptr()) } as usize;
    let backdrop = value
        .checked_sub(1)
        .and_then(|number| u32::try_from(number).ok())
        .and_then(Backdrop::from_number);
    let build = os::version().build;
    match backdrop {
        Some(
            Backdrop::Transparent | Backdrop::BlurBehind | Backdrop::Acrylic | Backdrop::Unified,
        ) => {
            set_accent(window, Accent::Disabled, 0);
        }
        Some(Backdrop::Mica) if build >= BUILD_11 => {
            extend_frame(window, i32::from(decorations));
            let (attribute, value) = if build >= BUILD_11_BACKDROPS {
                (DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE)
            } else {
                (DWMWA_MICA_EFFECT, 0)
            };
            set_attribute(window, attribute, value);
        }
        Some(Backdrop::Mica) | None => {}
    }
}

/// How many device pixels make one of `window`'s logical pixels.
pub(crate) fn scaling(window: HWND) -> f64 {
    // SAFETY: a window handle; zero for one that is not a window.
    let dpi = unsafe { GetDpiForWindow(window) };
    f64::from(if dpi == 0 { 96 } else { dpi }) / 96.0
}

/// `window`'s rectangle on the screen.
pub(crate) fn rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: a window handle, and a rectangle the call fills.
    (unsafe { GetWindowRect(window, &mut rect) } != 0).then_some(rect)
}

/// Bring `window` to the front, restored if it was minimized.
pub(crate) fn make_foreground(window: HWND) {
    // SAFETY: a window handle, for each call.
    unsafe {
        let command = if IsIconic(window) != 0 {
            SW_RESTORE
        } else {
            SW_SHOWNORMAL
        };
        ShowWindow(window, command);
        SetForegroundWindow(window);
    }
}

/// Whether Windows shows apps dark.
pub(crate) fn is_dark_theme() -> bool {
    let key = nul_terminated(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = nul_terminated("AppsUseLightTheme");
    let mut light = 0u32;
    let mut size = DWORD_SIZE;
    // SAFETY: NUL-terminated names, and a value of the size given.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut light).cast(),
            &mut size,
        )
    };
    status == 0 && light != 1
}

fn set_attribute(window: HWND, attribute: i32, value: i32) {
    // SAFETY: a window handle, and a value of the size given.
    unsafe {
        DwmSetWindowAttribute(
            window,
            attribute.cast_unsigned(),
            (&raw const value).cast::<c_void>(),
            DWORD_SIZE,
        )
    };
}

/// Extend DWM's frame into `window`: by `inset` at the top where it is
/// positive, as the shadow needs, or over the whole window for -1.
fn extend_frame(window: HWND, inset: i32) {
    let margins = if inset > 0 {
        MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: inset,
            cyBottomHeight: 0,
        }
    } else {
        MARGINS {
            cxLeftWidth: inset,
            cxRightWidth: inset,
            cyTopHeight: inset,
            cyBottomHeight: inset,
        }
    };
    // SAFETY: a window handle and margins that outlive the call.
    unsafe { DwmExtendFrameIntoClientArea(window, &margins) };
}

/// The accents of `SetWindowCompositionAttribute`.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Accent {
    Disabled = 0,
    TransparentGradient = 2,
    BlurBehind = 3,
    AcrylicBlurBehind = 4,
}

/// `ACCENT_POLICY`, which no header declares: `SetWindowCompositionAttribute`
/// is undocumented.
#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    animation: u32,
}

/// `WINDOWCOMPOSITIONATTRIBDATA`, as above.
#[repr(C)]
struct CompositionData {
    attribute: u32,
    data: *mut c_void,
    size: usize,
}

/// `WCA_ACCENT_POLICY`.
const ACCENT_POLICY: u32 = 0x13;

/// `SetWindowCompositionAttribute`'s type, written here since no header
/// declares it.
type SetWindowCompositionAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;

/// Set `window`'s accent to `accent`, tinted `color`. Whether user32 has the
/// call.
fn set_accent(window: HWND, accent: Accent, color: u32) -> bool {
    let Some(set) = set_window_composition_attribute() else {
        return false;
    };
    let acrylic = accent == Accent::AcrylicBlurBehind;
    // Acrylic takes no tint without any alpha.
    let color = if acrylic && color >> 24 == 0 {
        color | 1 << 24
    } else {
        color
    };
    let mut policy = AccentPolicy {
        state: accent as u32,
        flags: if acrylic { 0 } else { 2 },
        color,
        animation: 0,
    };
    let mut data = CompositionData {
        attribute: ACCENT_POLICY,
        data: (&raw mut policy).cast(),
        size: mem::size_of::<AccentPolicy>(),
    };
    // SAFETY: a window handle, and data that outlives the call.
    unsafe { set(window, &mut data) };
    true
}

fn set_window_composition_attribute() -> Option<SetWindowCompositionAttribute> {
    static FUNCTION: OnceLock<Option<SetWindowCompositionAttribute>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let user32 = nul_terminated("user32.dll");
        // SAFETY: a NUL-terminated name; the core imports from user32, so it
        // is loaded.
        let module = unsafe { GetModuleHandleW(user32.as_ptr()) };
        // SAFETY: a loaded module and a NUL-terminated name.
        let export =
            unsafe { GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr().cast()) }?;
        // SAFETY: user32's export of that name has this signature.
        Some(unsafe {
            mem::transmute::<unsafe extern "system" fn() -> isize, SetWindowCompositionAttribute>(
                export,
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrops_are_numbered_as_the_preload_numbers_them() {
        for number in 0..5 {
            assert_eq!(
                Backdrop::from_number(number).map(Backdrop::number),
                Some(number)
            );
        }
        assert_eq!(Backdrop::from_number(4), Some(Backdrop::Mica));
        assert_eq!(Backdrop::from_number(5), None);
    }

    #[test]
    fn user32_has_set_window_composition_attribute() {
        assert!(set_window_composition_attribute().is_some());
    }

    #[test]
    fn a_window_that_is_not_one_scales_by_one() {
        assert!((scaling(ptr::null_mut()) - 1.0).abs() < f64::EPSILON);
    }
}
