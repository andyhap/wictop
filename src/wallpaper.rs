//! Luminance behind the bar, for text color when the bar has no backdrop (`backdrop = "none"`).
//!
//! Primary: `sample` reads the pixels actually on screen (the monitor's top rows, excluding bar text, notch
//! and screen corners), so any wallpaper (slideshow, animated wallpaper apps) is picked up. Fallback if the
//! screen read fails: `measure` reads the wallpaper file. Measured only on events (start, new wallpaper,
//! display change, wake, unlock), on a one-off thread, with no recurring timer.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetSysColor,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, COLOR_DESKTOP, DIB_RGB_COLORS,
    SRCCOPY,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::config::Rgb;
use crate::system::{from_wide, Notify};
use crate::theme::luminance;

/// Size of the downscaled image and number of top rows averaged. A 1920x1080 wallpaper shrinks 8 times
/// (1 row = 8 px), so the top 3 rows = 24 px = the default bar height.
const W: u32 = 240;
const H: u32 = 135;
const ROWS: u32 = 3;

/// White text if the luminance behind the bar is below this. Derivation: white is used while its contrast is
/// still >= 3:1 (WCAG minimum for large text and UI elements), i.e. L <= 1.05 / 3 - 0.05 = 0.30 (linear
/// relative luminance). This module's measure (`theme::luminance`) uses raw sRGB components, so the limit
/// is sRGB-encoded: 1.055 * 0.30^(1/2.4) - 0.055 = 0.58.
pub const DARK_BELOW: f32 = 0.58;
/// Hysteresis band: the current decision flips only once luminance passes the limit by more than this, so
/// the text color doesn't flicker on a wallpaper right in the middle.
const HYSTERESIS: f32 = 0.04;
/// `Notify` value when reading the screen failed.
pub const SAMPLE_FAILED: usize = usize::MAX;
/// Screen rows read start at the second row (the very top one can be covered by an edge line).
const SAMPLE_TOP: i32 = 1;
const SAMPLE_ROWS: i32 = 3;

/// White text? `current` = the decision in effect (None = none yet).
pub fn is_dark(lum: f32, current: Option<bool>) -> bool {
    match current {
        Some(true) => lum < DARK_BELOW + HYSTERESIS,
        Some(false) => lum < DARK_BELOW - HYSTERESIS,
        None => lum < DARK_BELOW,
    }
}

/// Decision to use after one sample: `current` = in effect, `prev` = previous sample in the series, `dark` =
/// this sample. No decision yet: use it at once. Otherwise only when two consecutive samples agree.
pub fn settle(current: Option<bool>, prev: Option<bool>, dark: bool) -> Option<bool> {
    match current {
        None => Some(dark),
        Some(_) => (prev == Some(dark)).then_some(dark),
    }
}

/// Screen strip to read: columns `left..right` (screen coordinates) on the monitor's top rows `top`, minus
/// the `skip` column ranges (notch etc).
#[derive(Clone, Debug)]
pub struct Strip {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub skip: Vec<(i32, i32)>,
}

/// Reads the screen strip on a one-off thread; the result (luminance x 1000, or `SAMPLE_FAILED`) is sent
/// through `done`.
pub fn sample(strip: Strip, done: Notify) {
    std::thread::spawn(move || {
        let v = read_strip(&strip).map_or(SAMPLE_FAILED, |l| {
            (l.clamp(0.0, 1.0) * 1000.0).round() as usize
        });
        done.post(v);
    });
}

/// Average luminance of the screen strip; None on failure or if no columns remain.
fn read_strip(strip: &Strip) -> Option<f32> {
    let width = strip.right - strip.left;
    if width <= 0 {
        return None;
    }
    let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -SAMPLE_ROWS, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: local DC/bitmap, all freed before returning; `bits` is read only while the DIB lives, with the
    // requested length (width x SAMPLE_ROWS x 4).
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let result = match CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(dib) if !bits.is_null() => {
                let old = SelectObject(mem, dib.into());
                let copied = BitBlt(
                    mem,
                    0,
                    0,
                    width,
                    SAMPLE_ROWS,
                    Some(screen),
                    strip.left,
                    strip.top + SAMPLE_TOP,
                    SRCCOPY,
                )
                .is_ok();
                let out = copied.then(|| {
                    let len = (width * SAMPLE_ROWS * 4) as usize;
                    let px = core::slice::from_raw_parts(bits as *const u8, len);
                    masked_average(px, width, strip)
                });
                SelectObject(mem, old);
                let _ = DeleteObject(dib.into());
                out.flatten()
            }
            _ => None,
        };
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

/// Average luminance of BGRA pixels (rows `width` wide) outside the `skip` columns.
fn masked_average(bgra: &[u8], width: i32, strip: &Strip) -> Option<f32> {
    let (sum, n) = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let x = strip.left + (*i as i32 % width);
            !strip.skip.iter().any(|&(a, b)| x >= a && x < b)
        })
        .fold((0.0f32, 0u32), |(s, n), (_, p)| {
            (s + luminance(Rgb(p[2], p[1], p[0])), n + 1)
        });
    (n > 0).then(|| sum / n as f32)
}

/// Measure on another thread; the result (luminance x 1000) is sent through `done`.
pub fn measure(done: Notify) {
    std::thread::spawn(move || {
        let l = top_luminance().unwrap_or_else(|| {
            // SAFETY: no preconditions.
            let c = unsafe { GetSysColor(COLOR_DESKTOP) };
            luminance(Rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8))
        });
        done.post((l.clamp(0.0, 1.0) * 1000.0).round() as usize);
    });
}

fn path() -> Option<String> {
    let mut buffer = [0u16; 520];
    // SAFETY: local buffer with the length passed.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    Some(from_wide(&buffer)).filter(|p| !p.is_empty())
}

fn top_luminance() -> Option<f32> {
    let path = path()?;
    // SAFETY: COM is initialized and released on this thread; the pixel buffer is local.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = decode(&path).ok();
        CoUninitialize();
        result.map(|pixels| average(&pixels))
    }
}

/// Wallpaper scaled down to W x H, top rows only (BGRA).
unsafe fn decode(path: &str) -> Result<Vec<u8>> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let decoder = factory.CreateDecoderFromFilename(
        &windows::core::HSTRING::from(path),
        None,
        GENERIC_READ,
        WICDecodeMetadataCacheOnDemand,
    )?;
    let frame = decoder.GetFrame(0)?;
    let scaler = factory.CreateBitmapScaler()?;
    scaler.Initialize(&frame, W, H, WICBitmapInterpolationModeFant)?;
    let converter = factory.CreateFormatConverter()?;
    converter.Initialize(
        &scaler.cast::<IWICBitmapSource>()?,
        &GUID_WICPixelFormat32bppBGRA,
        WICBitmapDitherTypeNone,
        None,
        0.0,
        WICBitmapPaletteTypeCustom,
    )?;
    let mut pixels = vec![0u8; (W * ROWS * 4) as usize];
    let rect = windows::Win32::Graphics::Imaging::WICRect {
        X: 0,
        Y: 0,
        Width: W as i32,
        Height: ROWS as i32,
    };
    converter.CopyPixels(&rect, W * 4, &mut pixels)?;
    Ok(pixels)
}

/// Average luminance of BGRA pixels.
fn average(bgra: &[u8]) -> f32 {
    let n = bgra.len() / 4;
    if n == 0 {
        return 0.0;
    }
    let sum: f32 = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| luminance(Rgb(p[2], p[1], p[0])))
        .sum();
    sum / n as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hysteresis_keeps_the_current_choice_near_the_threshold() {
        // No decision yet: the limit as is.
        assert!(is_dark(0.57, None));
        assert!(!is_dark(0.59, None));
        // Currently white (dark background): flips only above 0.62.
        assert!(is_dark(0.61, Some(true)));
        assert!(!is_dark(0.63, Some(true)));
        // Currently black (light background): flips only below 0.54.
        assert!(!is_dark(0.55, Some(false)));
        assert!(is_dark(0.53, Some(false)));
    }

    #[test]
    fn dark_threshold_matches_three_to_one_white_contrast() {
        let edge = (DARK_BELOW * 255.0).round() as u8;
        let white = crate::theme::contrast_ratio(Rgb(255, 255, 255), Rgb(edge, edge, edge));
        assert!((white - 3.0).abs() < 0.05, "{white}");
    }

    #[test]
    fn a_change_needs_two_agreeing_samples() {
        // Start: the first sample is used at once.
        assert_eq!(settle(None, None, true), Some(true));
        // A single differing frame doesn't flip the decision.
        assert_eq!(settle(Some(false), None, true), None);
        assert_eq!(settle(Some(false), Some(false), true), None);
        // Two consecutive samples agree: used (the new wallpaper appears mid-series).
        assert_eq!(settle(Some(false), Some(true), true), Some(true));
        assert_eq!(settle(Some(true), Some(true), true), Some(true));
    }

    #[test]
    fn masked_average_skips_notch_columns() {
        // 4 columns x 1 row: black, white, white, black; screen columns 10..14.
        let px = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let strip = |skip| Strip {
            left: 10,
            right: 14,
            top: 0,
            skip,
        };
        assert!((masked_average(&px, 4, &strip(vec![])).unwrap() - 0.5).abs() < 1e-4);
        // The white columns (11..13) are skipped: only black remains.
        assert_eq!(masked_average(&px, 4, &strip(vec![(11, 13)])), Some(0.0));
        assert_eq!(masked_average(&px, 4, &strip(vec![(0, 100)])), None);
    }

    #[test]
    fn averages() {
        assert_eq!(average(&[]), 0.0);
        assert!((average(&[255, 255, 255, 255, 0, 0, 0, 255]) - 0.5).abs() < 1e-4);
        // Pure blue is dark, pure green is light.
        assert!(average(&[255, 0, 0, 255]) < 0.1);
        assert!(average(&[0, 255, 0, 255]) > 0.7);
    }
}
