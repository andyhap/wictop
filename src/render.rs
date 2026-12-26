//! Direct2D on top of DirectComposition. The compositor keeps the drawn content, so there is no render
//! loop: drawing happens only when the content changes.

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

/// One graphics device for all windows, so RAM isn't doubled.
#[derive(Clone)]
pub struct Gpu(IDCompositionDesktopDevice, ID2D1Device);

impl Gpu {
    pub fn new() -> Result<Self> {
        // WARP first: for a bar this thin, CPU rendering uses far less RAM than the GPU driver.
        let d3d =
            d3d_device(D3D_DRIVER_TYPE_WARP).or_else(|_| d3d_device(D3D_DRIVER_TYPE_HARDWARE))?;
        // SAFETY: COM objects are created and used on the same UI thread.
        unsafe {
            let d2d = D2D1CreateDevice(&d3d.cast::<IDXGIDevice>()?, None)?;
            Ok(Self(DCompositionCreateDevice2(&d2d)?, d2d))
        }
    }

    /// Frees Direct2D's internal caches (glyphs, temporary bitmaps) after a large window closes, so the
    /// memory that window used is returned.
    pub fn trim(&self) {
        // SAFETY: the device is alive; this only clears caches.
        unsafe { self.1.ClearResources(0) };
    }

    /// The same Direct2D device, for Windows.UI.Composition (menus).
    pub fn d2d(&self) -> &ID2D1Device {
        &self.1
    }
}

/// The surface of one window. The compositor keeps the drawing, so there is no render loop.
pub struct Canvas {
    gpu: Gpu,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual2,
    surface: Option<(IDCompositionSurface, u32, u32)>,
}

impl Canvas {
    pub fn new(gpu: &Gpu, hwnd: HWND) -> Result<Self> {
        // SAFETY: hwnd is alive; all objects are on one thread.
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

    /// Opacity and vertical offset of the whole window content (bar reveal animation). Fails if the
    /// compositor lacks IDCompositionVisual3; the caller then hides nothing.
    pub fn set_reveal(&self, opacity: f32, offset_y: f32) -> Result<()> {
        // SAFETY: the visual belongs to this canvas; all objects are on one thread.
        unsafe {
            let visual: windows::Win32::Graphics::DirectComposition::IDCompositionVisual3 =
                self.visual.cast()?;
            visual.SetOpacity2(opacity)?;
            visual.SetOffsetY2(offset_y)?;
            self.gpu.0.Commit()
        }
    }

    /// `paint` draws in logical pixels (`scale` = DPI / 96) on a transparent surface.
    pub fn frame(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        // SAFETY: BeginDraw is always paired with EndDraw; there is no `?` in between.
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
    /// Like [`Canvas::frame`] but updates only `dirty` (physical pixels: left, top, right, bottom). Only that
    /// area is cleared and redrawn; the rest stays. The surface must already have been drawn in full at this
    /// size, otherwise returns `Ok(false)` without drawing.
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
        // SAFETY: BeginDraw is always paired with EndDraw; there is no `?` in between.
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

/// Like [`prepare`] but clears only `update` (physical pixels, window-relative) and clips all later drawing
/// to it. Pair with `PopAxisAlignedClip`.
fn prepare_clipped(dc: &ID2D1DeviceContext, scale: f32, offset: POINT, update: RECT) {
    // BeginDraw(update) returns `offset` = where the top-left of `update` sits in the atlas: surface point
    // (x, y) lands at offset + (x - update.left, y - update.top).
    let origin = POINT {
        x: offset.x - update.left,
        y: offset.y - update.top,
    };
    // SAFETY: called between BeginDraw and EndDraw.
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

/// Sets up the context returned by BeginDraw: logical pixel units (`scale` = DPI / 96) starting at `offset`
/// (position in the compositor atlas), grayscale text (transparent surface), background cleared.
pub fn prepare(dc: &ID2D1DeviceContext, scale: f32, offset: POINT) {
    // SAFETY: called between BeginDraw and EndDraw.
    unsafe {
        // Coordinates are in pixels; DPI scaling goes through the transform so the atlas offset stays exact.
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: offset.x as f32,
            M32: offset.y as f32,
        });
        // Transparent surface: ClearType can't work, so set grayscale explicitly.
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        dc.Clear(None);
    }
}

fn d3d_device(driver: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    // SAFETY: only `device` is requested as output.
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

/// `wanted` if installed, otherwise `fallback`.
pub fn font_family(factory: &IDWriteFactory, wanted: &str, fallback: &str) -> HSTRING {
    let wanted = HSTRING::from(wanted);
    let (mut index, mut exists) = (0u32, false.into());
    // SAFETY: outputs go to local variables.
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
