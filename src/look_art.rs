//! Gambar pratinjau tiga gaya visual (Sequoia, Tahoe, Golden Gate) di Settings > Appearance.
//!
//! JPEG 480x300 ditanam di exe (`include_bytes!`), didekode sekali lewat WIC per perangkat Direct2D lalu
//! disimpan sebagai bitmap. Bila apa pun gagal (WIC, dekode, bitmap), pemanggil memakai pratinjau buatan
//! kode, jadi kartu tidak pernah kosong.

use std::cell::RefCell;

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BITMAP_PROPERTIES, D2D1_BRUSH_PROPERTIES, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Matrix3x2;

use crate::config::LookStyle;
use crate::ui_util::rounded;

/// Ukuran piksel gambar sumber.
const SRC_W: f32 = 480.0;
const SRC_H: f32 = 300.0;

fn bytes(look: LookStyle) -> &'static [u8] {
    match look {
        LookStyle::Sequoia => include_bytes!("../assets/look-sequoia.jpg"),
        LookStyle::Tahoe => include_bytes!("../assets/look-tahoe.jpg"),
        LookStyle::GoldenGate => include_bytes!("../assets/look-golden-gate.jpg"),
    }
}

fn index(look: LookStyle) -> usize {
    match look {
        LookStyle::Sequoia => 0,
        LookStyle::Tahoe => 1,
        LookStyle::GoldenGate => 2,
    }
}

/// Bitmap per gaya untuk satu perangkat D2D (kunci: pointer perangkat).
type Cache = (usize, [Option<ID2D1Bitmap>; 3]);

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// Dekode JPEG ke bitmap D2D piksel-murni; None bila gagal.
fn decode(dc: &ID2D1DeviceContext, data: &[u8]) -> Option<ID2D1Bitmap> {
    // SAFETY: objek WIC lokal; COM aktif di thread UI; `data` hidup selama dekode (disalin ke bitmap).
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(data).ok()?;
        let decoder = wic
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).ok()?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let target: ID2D1RenderTarget = dc.cast().ok()?;
        target
            .CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr().cast()),
                w * 4,
                &props,
            )
            .ok()
    }
}

fn bitmap(dc: &ID2D1DeviceContext, look: LookStyle) -> Option<ID2D1Bitmap> {
    // SAFETY: hanya membaca pointer perangkat sebagai kunci cache.
    let key = unsafe { dc.GetDevice().ok()?.as_raw() as usize };
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|(k, _)| *k != key) {
            *c = Some((key, [None, None, None]));
        }
        let slots = &mut c.as_mut()?.1;
        let i = index(look);
        if slots[i].is_none() {
            slots[i] = decode(dc, bytes(look));
        }
        slots[i].clone()
    })
}

/// Gambar pratinjau `look` memenuhi `r` (potong tengah bila rasio berbeda) dengan sudut membulat
/// `radius` dan keburaman `opacity`. false = gagal (pemanggil menggambar pengganti).
///
/// # Safety
/// Dipanggil di antara BeginDraw dan EndDraw.
pub unsafe fn draw(
    dc: &ID2D1DeviceContext,
    look: LookStyle,
    r: D2D_RECT_F,
    radius: f32,
    opacity: f32,
) -> bool {
    let Some(bmp) = bitmap(dc, look) else {
        return false;
    };
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let s = (w / SRC_W).max(h / SRC_H);
    let (ox, oy) = (
        r.left + (w - SRC_W * s) / 2.0,
        r.top + (h - SRC_H * s) / 2.0,
    );
    let brush = dc.CreateBitmapBrush(
        &bmp,
        Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        }),
        Some(&D2D1_BRUSH_PROPERTIES {
            opacity,
            transform: Matrix3x2 {
                M11: s,
                M12: 0.0,
                M21: 0.0,
                M22: s,
                M31: ox,
                M32: oy,
            },
        }),
    );
    let Ok(brush) = brush else {
        return false;
    };
    dc.FillRoundedRectangle(&rounded(r, radius), &brush);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_images_are_jpegs_of_reasonable_size() {
        for look in [LookStyle::Sequoia, LookStyle::Tahoe, LookStyle::GoldenGate] {
            let b = bytes(look);
            assert_eq!(&b[..3], &[0xFF, 0xD8, 0xFF], "{look:?} bukan JPEG");
            assert!(
                (4_000..120_000).contains(&b.len()),
                "{look:?}: {} byte",
                b.len()
            );
        }
    }
}
