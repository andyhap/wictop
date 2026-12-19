//! Luminans wallpaper di bawah bar, untuk warna teks saat bar tanpa latar (`backdrop = "none"`).
//! Diukur hanya saat mulai dan saat Windows mengumumkan
//! wallpaper baru (WM_SETTINGCHANGE SPI_SETDESKWALLPAPER), di thread sekali pakai.

use windows::core::{Interface, Result};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_DESKTOP};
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

/// Ukuran gambar kecil yang dibaca dan jumlah baris atas yang dirata-rata.
const W: u32 = 96;
const H: u32 = 54;
const ROWS: u32 = 3;

/// Ukur di thread lain; hasil (luminans x 1000) dikirim lewat `done`.
pub fn measure(done: Notify) {
    std::thread::spawn(move || {
        let l = top_luminance().unwrap_or_else(|| {
            // SAFETY: tanpa prasyarat.
            let c = unsafe { GetSysColor(COLOR_DESKTOP) };
            luminance(Rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8))
        });
        done.post((l.clamp(0.0, 1.0) * 1000.0).round() as usize);
    });
}

fn path() -> Option<String> {
    let mut buffer = [0u16; 520];
    // SAFETY: buffer lokal dengan panjang yang dikirim.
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
    // SAFETY: COM diinisialisasi dan dilepas di thread ini; buffer piksel lokal.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = decode(&path).ok();
        CoUninitialize();
        result.map(|pixels| average(&pixels))
    }
}

/// Wallpaper diperkecil ke W x H, baris teratas saja (BGRA).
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

/// Rata-rata luminans piksel BGRA.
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
    fn averages() {
        assert_eq!(average(&[]), 0.0);
        assert!((average(&[255, 255, 255, 255, 0, 0, 0, 255]) - 0.5).abs() < 1e-4);
        // Biru murni gelap, hijau murni terang.
        assert!(average(&[255, 0, 0, 255]) < 0.1);
        assert!(average(&[0, 255, 0, 255]) > 0.7);
    }
}
