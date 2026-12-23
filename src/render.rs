//! Direct2D di atas DirectComposition. Gambar disimpan compositor, jadi tidak ada loop render:
//! Menggambar hanya saat isi berubah.

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDesktopDevice, IDCompositionSurface,
    IDCompositionTarget, IDCompositionVisual2,
};
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;

use windows_numerics::Matrix3x2;

use crate::config::Rgb;

/// Satu perangkat grafis untuk semua jendela, supaya RAM tidak dobel.
#[derive(Clone)]
pub struct Gpu(IDCompositionDesktopDevice, ID2D1Device);

impl Gpu {
    pub fn new() -> Result<Self> {
        // WARP dulu: untuk bar setipis ini render CPU jauh lebih hemat RAM daripada driver GPU.
        let d3d =
            d3d_device(D3D_DRIVER_TYPE_WARP).or_else(|_| d3d_device(D3D_DRIVER_TYPE_HARDWARE))?;
        // SAFETY: objek COM dibuat dan dipakai di thread UI yang sama.
        unsafe {
            let d2d = D2D1CreateDevice(&d3d.cast::<IDXGIDevice>()?, None)?;
            Ok(Self(DCompositionCreateDevice2(&d2d)?, d2d))
        }
    }

    /// Lepas cache internal Direct2D (glyph, bitmap sementara) setelah jendela besar ditutup,
    /// supaya memori yang dipakai jendela itu kembali.
    pub fn trim(&self) {
        // SAFETY: perangkat hidup; hanya membersihkan cache.
        unsafe { self.1.ClearResources(0) };
    }

    /// Perangkat Direct2D yang sama, untuk Windows.UI.Composition (menu).
    pub fn d2d(&self) -> &ID2D1Device {
        &self.1
    }
}

/// Permukaan satu jendela. Gambar disimpan compositor, jadi tidak ada loop render.
pub struct Canvas {
    gpu: Gpu,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
    surface: Option<(IDCompositionSurface, u32, u32)>,
}

impl Canvas {
    pub fn new(gpu: &Gpu, hwnd: HWND) -> Result<Self> {
        // SAFETY: hwnd hidup; semua objek satu thread.
        unsafe {
            let target = gpu.0.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.0.CreateVisual()?;
            target.SetRoot(&visual)?;
            Ok(Self {
                gpu: gpu.clone(),
                _target: target,
                visual,
                surface: None,
            })
        }
    }

    /// Opasitas dan geseran vertikal seluruh isi jendela (animasi muncul bar). Gagal bila compositor
    /// tidak mendukung IDCompositionVisual3; pemanggil lalu tidak menyembunyikan apa pun.
    pub fn set_reveal(&self, opacity: f32, offset_y: f32) -> Result<()> {
        // SAFETY: visual milik kanvas ini; semua objek satu thread.
        unsafe {
            let visual: windows::Win32::Graphics::DirectComposition::IDCompositionVisual3 =
                self.visual.cast()?;
            visual.SetOpacity2(opacity)?;
            visual.SetOffsetY2(offset_y)?;
            self.gpu.0.Commit()
        }
    }

    /// `paint` menggambar dalam piksel logis (`scale` = DPI / 96) di permukaan transparan.
    pub fn frame(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        // SAFETY: BeginDraw selalu dipasangkan dengan EndDraw; tidak ada `?` di antaranya.
        unsafe {
            let surface = match &self.surface {
                Some((s, w, h)) if (*w, *h) == (width, height) => s.clone(),
                _ => {
                    let s = self.gpu.0.CreateSurface(
                        width,
                        height,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )?;
                    self.visual.SetContent(&s)?;
                    self.surface = Some((s.clone(), width, height));
                    s
                }
            };

            let mut offset = POINT::default();
            let full = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            let dc: ID2D1DeviceContext = surface.BeginDraw(Some(&full), &mut offset)?;
            prepare(&dc, scale, offset);
            let painted = paint(&dc);
            surface.EndDraw()?;
            painted?;
            self.gpu.0.Commit()
        }
    }
}

impl Canvas {
    /// Seperti [`Canvas::frame`] tetapi hanya memperbarui `dirty` (piksel fisik: kiri, atas, kanan,
    /// bawah). Hanya area itu yang dikosongkan dan digambar ulang; sisanya tetap. Permukaan harus
    /// sudah pernah digambar penuh pada ukuran ini, kalau tidak, kembali `Ok(false)` tanpa menggambar.
    pub fn frame_rect(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        dirty: (i32, i32, i32, i32),
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<bool> {
        let Some((surface, w, h)) = self.surface.as_ref() else {
            return Ok(false);
        };
        if (*w, *h) != (width, height) {
            return Ok(false);
        }
        let surface = surface.clone();
        let (l, t) = (dirty.0.max(0), dirty.1.max(0));
        let (r, b) = (dirty.2.min(width as i32), dirty.3.min(height as i32));
        if r <= l || b <= t {
            return Ok(true);
        }
        // SAFETY: BeginDraw selalu dipasangkan dengan EndDraw; tidak ada `?` di antaranya.
        unsafe {
            let update = RECT {
                left: l,
                top: t,
                right: r,
                bottom: b,
            };
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(Some(&update), &mut offset)?;
            prepare_clipped(&dc, scale, offset, update);
            let painted = paint(&dc);
            dc.PopAxisAlignedClip();
            surface.EndDraw()?;
            painted?;
            self.gpu.0.Commit()?;
        }
        Ok(true)
    }
}

/// Seperti [`prepare`] tetapi hanya mengosongkan `update` (piksel fisik, relatif ke jendela) dan
/// menjepit semua gambar berikutnya ke sana. Pasangkan dengan `PopAxisAlignedClip`.
fn prepare_clipped(dc: &ID2D1DeviceContext, scale: f32, offset: POINT, update: RECT) {
    // BeginDraw(update) memberi `offset` = tempat pojok kiri-atas `update` di atlas: titik (x, y)
    // permukaan jatuh di offset + (x - update.left, y - update.top).
    let origin = POINT {
        x: offset.x - update.left,
        y: offset.y - update.top,
    };
    // SAFETY: dipanggil di antara BeginDraw dan EndDraw.
    unsafe {
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: origin.x as f32,
            M32: origin.y as f32,
        });
        dc.PushAxisAlignedClip(
            &windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                left: update.left as f32,
                top: update.top as f32,
                right: update.right as f32,
                bottom: update.bottom as f32,
            },
            windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
        );
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        dc.Clear(None);
        dc.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: origin.x as f32,
            M32: origin.y as f32,
        });
    }
}

/// Siapkan konteks hasil BeginDraw: satuan piksel logis (`scale` = DPI / 96) mulai dari `offset`
/// (posisi di atlas compositor), teks grayscale (permukaan transparan), latar dikosongkan.
pub fn prepare(dc: &ID2D1DeviceContext, scale: f32, offset: POINT) {
    // SAFETY: dipanggil di antara BeginDraw dan EndDraw.
    unsafe {
        // Koordinat memakai piksel; skala DPI lewat transform supaya offset atlas tetap tepat.
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: offset.x as f32,
            M32: offset.y as f32,
        });
        // Permukaan transparan: ClearType tidak bisa, jadi grayscale secara eksplisit.
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        dc.Clear(None);
    }
}

fn d3d_device(driver: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    // SAFETY: hanya `device` yang diminta sebagai keluaran.
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(windows::core::Error::empty)
}

/// `wanted` kalau terpasang, selain itu `fallback`.
pub fn font_family(factory: &IDWriteFactory, wanted: &str, fallback: &str) -> HSTRING {
    let wanted = HSTRING::from(wanted);
    let (mut index, mut exists) = (0u32, false.into());
    // SAFETY: keluaran ke variabel lokal.
    let found = unsafe {
        let mut fonts = None;
        factory.GetSystemFontCollection(&mut fonts, false).is_ok()
            && fonts.is_some_and(|f| {
                f.FindFamilyName(&wanted, &mut index, &mut exists).is_ok() && exists.as_bool()
            })
    };
    if found {
        wanted
    } else {
        HSTRING::from(fallback)
    }
}

pub fn color(c: Rgb, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.0 as f32 / 255.0,
        g: c.1 as f32 / 255.0,
        b: c.2 as f32 / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}
