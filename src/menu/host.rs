//! Menu window surfaces. Main path is Windows.UI.Composition: a "host backdrop" visual (DWM blur of what
//! is behind the window; Windows picks the blur radius) clipped to an antialiased rounded rectangle, with
//! a Direct2D surface on top for the shadow and card. Fallback when the compositor is unavailable:
//! plain DirectComposition without blur (color layer only).
//!
//! Glass material per look (no screen capture, no render loop; DWM does everything on the GPU):
//! - Classic: plain host backdrop.
//! - Clear: host backdrop + D2D saturation (vibrancy; DWM already blurs, so the glass stays clear).
//! - Frosted: host backdrop + extra Gaussian blur + saturation (milky glass).
//!
//! If the driver rejects the effect chain, it falls back to the plain host backdrop.
//!
//! Visual units on a DesktopWindowTarget are physical pixels.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{h, implement, Interface, Result, BOOL, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue, Size, TimeSpan};
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::Effects::{
    IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectSource_Impl, IGraphicsEffect_Impl,
};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{E_INVALIDARG, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, CLSID_D2D1Saturation, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionDrawingSurface, CompositionEasingFunction,
    CompositionEffectFactory, CompositionEffectSourceParameter, CompositionGraphicsDevice,
    CompositionRoundedRectangleGeometry, CompositionStretch, Compositor, ContainerVisual,
    SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::glass::Recipe;
use crate::motion::{Curve, Motion};
use crate::render::{prepare, Canvas, Gpu};
use crate::theme::GlassMaterial;

/// DWMWA_USE_HOSTBACKDROPBRUSH: allows a host backdrop brush on this window.
const USE_HOST_BACKDROP: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(17);

/// D2D effect property values for Composition (order = D2D property index).
#[derive(Clone, Copy)]
enum Prop {
    F32(f32),
    U32(u32),
}

/// One built-in D2D effect described to Composition (Win2D normally does this).
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2dEffect {
    name: RefCell<HSTRING>,
    id: GUID,
    props: Vec<Prop>,
    source: IGraphicsEffectSource,
}

impl D2dEffect {
    fn wrap(id: GUID, props: Vec<Prop>, source: IGraphicsEffectSource) -> IGraphicsEffect {
        D2dEffect {
            name: RefCell::new(HSTRING::new()),
            id,
            props,
            source,
        }
        .into()
    }
}

impl IGraphicsEffect_Impl for D2dEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for D2dEffect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for D2dEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(
        &self,
        _name: &PCWSTR,
        _index: *mut u32,
        _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        // No property is animated by name.
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        let value = match self.props.get(index as usize) {
            Some(Prop::F32(v)) => PropertyValue::CreateSingle(*v)?,
            Some(Prop::U32(v)) => PropertyValue::CreateUInt32(*v)?,
            None => return Err(E_INVALIDARG.into()),
        };
        value.cast()
    }
    fn GetSource(&self, _index: u32) -> Result<IGraphicsEffectSource> {
        Ok(self.source.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

fn source() -> Result<IGraphicsEffectSource> {
    CompositionEffectSourceParameter::Create(h!("src"))?.cast()
}

/// D2D Gaussian blur: deviation, SPEED optimization (0), HARD border (1) so edges do not darken.
fn blur(sigma: f32, input: IGraphicsEffectSource) -> IGraphicsEffect {
    D2dEffect::wrap(
        CLSID_D2D1GaussianBlur,
        vec![Prop::F32(sigma), Prop::U32(0), Prop::U32(1)],
        input,
    )
}

fn saturate(amount: f32, input: IGraphicsEffectSource) -> IGraphicsEffect {
    D2dEffect::wrap(CLSID_D2D1Saturation, vec![Prop::F32(amount)], input)
}

/// Glass recipe per material (`glass::Recipe`), from the most complete to the simplest.
fn glass_factory(
    compositor: &Compositor,
    material: GlassMaterial,
) -> Option<CompositionEffectFactory> {
    let recipe = Recipe::of(material)?;
    let recipes: Vec<Box<dyn Fn() -> Result<IGraphicsEffect>>> = vec![
        Box::new(move || {
            if recipe.blur > 0.0 {
                Ok(saturate(
                    recipe.saturation,
                    blur(recipe.blur, source()?).cast()?,
                ))
            } else {
                Ok(saturate(recipe.saturation, source()?))
            }
        }),
        Box::new(move || Ok(saturate(recipe.saturation, source()?))),
    ];
    recipes.iter().find_map(|make| {
        make()
            .ok()
            .and_then(|fx| compositor.CreateEffectFactory(&fx).ok())
    })
}

/// Shared compositor for the UI thread. Created when the first menu opens and then kept (it is light);
/// each menu's surfaces and visuals are released when the menu closes.
pub struct Composer {
    _queue: DispatcherQueueController,
    compositor: Compositor,
    device: CompositionGraphicsDevice,
    clear_fx: Option<CompositionEffectFactory>,
    frosted_fx: Option<CompositionEffectFactory>,
}

impl Composer {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        // SAFETY: this UI thread is already a COM STA; the dispatcher queue belongs to this thread and is
        // pumped by the existing message loop.
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })?;
            let compositor = Compositor::new()?;
            let device = compositor
                .cast::<ICompositorInterop>()?
                .CreateGraphicsDevice(gpu.d2d())?;
            let clear_fx = glass_factory(&compositor, GlassMaterial::Clear);
            let frosted_fx = glass_factory(&compositor, GlassMaterial::Frosted);
            Ok(Self {
                _queue: queue,
                compositor,
                device,
                clear_fx,
                frosted_fx,
            })
        }
    }

    fn backdrop_brush(&self, material: GlassMaterial) -> Result<CompositionBrush> {
        let host = self.compositor.CreateHostBackdropBrush()?;
        let factory = match material {
            GlassMaterial::Classic => None,
            GlassMaterial::Clear => self.clear_fx.as_ref(),
            GlassMaterial::Frosted => self.frosted_fx.as_ref(),
        };
        if let Some(brush) = factory.and_then(|f| f.CreateBrush().ok()) {
            if brush.SetSourceParameter(h!("src"), &host).is_ok() {
                return brush.cast();
            }
        }
        host.cast()
    }
}

/// Contents of one menu window.
pub enum Host {
    Glass(Glass),
    Plain(Plain),
}

pub struct Glass {
    _target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
    brush: CompositionBrush,
    backdrop: SpriteVisual,
    clip: CompositionRoundedRectangleGeometry,
    /// Separate glass pieces (Clear/Frosted Control Center modules), sharing `brush`.
    pieces: Vec<(SpriteVisual, CompositionRoundedRectangleGeometry)>,
    piece_rects: Vec<[f32; 6]>,
    blur: bool,
    shadow: (SpriteVisual, CompositionDrawingSurface),
    content: (SpriteVisual, CompositionDrawingSurface),
    size: (u32, u32),
}

pub struct Plain {
    canvas: Canvas,
    size: (u32, u32),
}

fn set_attribute(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: BOOL) {
    // SAFETY: the size passed matches the size of `value`.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            &value as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

impl Host {
    pub fn new(
        composer: Option<&Composer>,
        gpu: &Gpu,
        hwnd: HWND,
        material: GlassMaterial,
    ) -> Result<Self> {
        match composer {
            Some(c) => Glass::new(c, hwnd, material).map(Host::Glass),
            None => Ok(Host::Plain(Plain {
                canvas: Canvas::new(gpu, hwnd)?,
                size: (0, 0),
            })),
        }
    }

    /// Size of the window `window` (pixels), card at `card` (x, y, w, h in pixels), corner `radius`
    /// in pixels, `blur` = show the blur behind the card.
    pub fn arrange(
        &mut self,
        window: (u32, u32),
        card: (f32, f32, f32, f32),
        radius: f32,
        blur: bool,
    ) -> Result<()> {
        match self {
            Host::Glass(g) => g.arrange(window, card, radius, blur),
            Host::Plain(p) => {
                p.size = window;
                Ok(())
            }
        }
    }

    /// Glass only behind these pieces (x, y, w, h, radius; pixels), not behind the whole card.
    /// Empty = back to a single card.
    pub fn set_pieces(&mut self, pieces: &[[f32; 6]]) {
        if let Host::Glass(g) = self {
            let _ = g.set_pieces(pieces);
        }
    }

    /// Paint the card, and the shadow if `shadow_changed` (the Glass path keeps the shadow on its own
    /// surface; the fallback path always paints both).
    pub fn draw(
        &mut self,
        scale: f32,
        shadow_changed: bool,
        shadow: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
        content: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        match self {
            Host::Glass(g) => {
                if shadow_changed {
                    draw_surface(&g.shadow.1, scale, shadow)?;
                }
                draw_surface(&g.content.1, scale, content)
            }
            Host::Plain(p) => {
                let (w, h) = p.size;
                p.canvas.frame(w, h, scale, |dc| {
                    shadow(dc)?;
                    content(dc)
                })
            }
        }
    }

    /// Close animation (fade + shrink) following `motion`; duration = `motion.fade_out.ms`.
    pub fn close_anim(
        &self,
        composer: Option<&Composer>,
        anchor: (f32, f32),
        motion: &Motion,
    ) -> bool {
        match (self, composer) {
            (Host::Glass(g), Some(c)) => g.close_anim(c, anchor, motion).is_ok(),
            _ => false,
        }
    }

    /// Open animation (fade + scale) following `motion`. Skipped on the fallback path.
    pub fn open_anim(&self, composer: Option<&Composer>, anchor: (f32, f32), motion: &Motion) {
        if let (Host::Glass(g), Some(c)) = (self, composer) {
            let _ = g.open_anim(c, anchor, motion);
        }
    }

    /// Smooth submenu open animation (fade + scale 0.965 -> 1 + 5 px horizontal slide).
    pub fn open_submenu_anim(&self, composer: Option<&Composer>, anchor: (f32, f32), slide_x: f32) {
        if let (Host::Glass(g), Some(c)) = (self, composer) {
            let _ = g.open_submenu_anim(c, anchor, slide_x);
        }
    }
}

fn draw_surface(
    surface: &CompositionDrawingSurface,
    scale: f32,
    paint: &dyn Fn(&ID2D1DeviceContext) -> Result<()>,
) -> Result<()> {
    // SAFETY: BeginDraw is always paired with EndDraw.
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
        prepare(&dc, scale, offset);
        let painted = paint(&dc);
        interop.EndDraw()?;
        painted
    }
}

fn vec2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn vec3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 1.0 }
}

fn span(ms: u32) -> TimeSpan {
    TimeSpan {
        Duration: ms as i64 * 10_000,
    }
}

/// Keyframes for one curve: bezier = one keyframe at 1.0 with its cubic easing; spring = samples every
/// ~16 ms (linear in between; DWM still interpolates per screen frame).
/// `put` receives (progress, curve value, easing).
fn insert_curve(
    compositor: &Compositor,
    ms: u32,
    curve: Curve,
    mut put: impl FnMut((f32, f32, CompositionEasingFunction)) -> Result<()>,
) -> Result<()> {
    match curve {
        Curve::Bezier(x1, y1, x2, y2) => {
            let ease = compositor.CreateCubicBezierEasingFunction(vec2(x1, y1), vec2(x2, y2))?;
            put((1.0, 1.0, ease.cast()?))
        }
        Curve::Spring(..) => {
            let linear: CompositionEasingFunction =
                compositor.CreateLinearEasingFunction()?.cast()?;
            let steps = (ms / 16).clamp(8, 48);
            for i in 1..=steps {
                let p = i as f32 / steps as f32;
                put((p, curve.at(p * ms as f32, ms), linear.clone()))?;
            }
            Ok(())
        }
    }
}

impl Glass {
    fn new(c: &Composer, hwnd: HWND, material: GlassMaterial) -> Result<Self> {
        set_attribute(hwnd, USE_HOST_BACKDROP, true.into());
        let compositor = &c.compositor;
        // SAFETY: our own hwnd; the target is created on the window's owner thread.
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, true)?
        };
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;

        let surface_visual = || -> Result<(SpriteVisual, CompositionDrawingSurface)> {
            let surface = c.device.CreateDrawingSurface(
                Size {
                    Width: 1.0,
                    Height: 1.0,
                },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&brush)?;
            Ok((visual, surface))
        };
        let shadow = surface_visual()?;
        let content = surface_visual()?;

        let brush = c.backdrop_brush(material)?;
        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetBrush(&brush)?;
        let clip = compositor.CreateRoundedRectangleGeometry()?;
        backdrop.SetClip(&compositor.CreateGeometricClipWithGeometry(&clip)?)?;

        let children = root.Children()?;
        children.InsertAtTop(&shadow.0)?;
        children.InsertAtTop(&backdrop)?;
        children.InsertAtTop(&content.0)?;
        Ok(Self {
            _target: target,
            compositor: compositor.clone(),
            root,
            brush,
            backdrop,
            clip,
            pieces: Vec::new(),
            piece_rects: Vec::new(),
            blur: true,
            shadow,
            content,
            size: (0, 0),
        })
    }

    fn set_pieces(&mut self, rects: &[[f32; 6]]) -> Result<()> {
        if self.piece_rects == rects {
            return Ok(());
        }
        self.piece_rects = rects.to_vec();
        while self.pieces.len() < rects.len() {
            let visual = self.compositor.CreateSpriteVisual()?;
            visual.SetBrush(&self.brush)?;
            let geo = self.compositor.CreateRoundedRectangleGeometry()?;
            visual.SetClip(&self.compositor.CreateGeometricClipWithGeometry(&geo)?)?;
            self.root.Children()?.InsertAbove(&visual, &self.backdrop)?;
            self.pieces.push((visual, geo));
        }
        for (i, (visual, geo)) in self.pieces.iter().enumerate() {
            match rects.get(i) {
                Some(&[x, y, w, h, r, a]) => {
                    visual.SetOpacity(a)?;
                    visual.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
                    visual.SetSize(vec2(w, h))?;
                    geo.SetSize(vec2(w, h))?;
                    geo.SetCornerRadius(vec2(r, r))?;
                    visual.SetIsVisible(self.blur)?;
                }
                None => visual.SetIsVisible(false)?,
            }
        }
        self.backdrop.SetIsVisible(self.blur && rects.is_empty())?;
        Ok(())
    }

    fn arrange(
        &mut self,
        window: (u32, u32),
        card: (f32, f32, f32, f32),
        radius: f32,
        blur: bool,
    ) -> Result<()> {
        let (w, h) = (window.0 as f32, window.1 as f32);
        if self.size != window {
            self.size = window;
            for (visual, surface) in [&self.shadow, &self.content] {
                // SAFETY: new size for our own surface.
                unsafe {
                    surface
                        .cast::<ICompositionDrawingSurfaceInterop>()?
                        .Resize(SIZE {
                            cx: window.0 as i32,
                            cy: window.1 as i32,
                        })?;
                }
                visual.SetSize(vec2(w, h))?;
            }
        }
        let (x, y, cw, ch) = card;
        self.blur = blur;
        self.backdrop.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        self.backdrop.SetSize(vec2(cw, ch))?;
        self.backdrop
            .SetIsVisible(blur && self.piece_rects.is_empty())?;
        self.clip.SetSize(vec2(cw, ch))?;
        self.clip.SetCornerRadius(vec2(radius, radius))?;
        for (visual, _) in self.pieces.iter().take(self.piece_rects.len()) {
            visual.SetIsVisible(blur)?;
        }
        Ok(())
    }

    /// Close: opacity 1 -> 0 and scale 1 -> `scale_to` following `Motion`, starting from the current
    /// values (closing mid-open stays smooth).
    fn close_anim(&self, c: &Composer, anchor: (f32, f32), m: &Motion) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        let ms = m.fade_out.ms;
        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        insert_curve(compositor, ms, m.fade_out.curve, |k| {
            opacity.InsertKeyFrameWithEasingFunction(k.0, 1.0 - k.1, &k.2)
        })?;
        opacity.SetDuration(span(ms))?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        insert_curve(compositor, ms, m.scale_out, |k| {
            let v = 1.0 - (1.0 - m.scale_to) * k.1;
            scale.InsertKeyFrameWithEasingFunction(k.0, vec3(v, v), &k.2)
        })?;
        scale.SetDuration(span(ms))?;
        self.root.StartAnimation(h!("Scale"), &scale)
    }

    /// Open: opacity 0 -> 1 and scale `scale_from` -> 1 following `Motion` (the panel is not moved while
    /// opening).
    fn open_anim(&self, c: &Composer, anchor: (f32, f32), m: &Motion) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        self.root.SetOffset(Vector3 {
            X: 0.0,
            Y: 0.0,
            Z: 0.0,
        })?;
        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        opacity.InsertKeyFrame(0.0, 0.0)?;
        insert_curve(compositor, m.fade_in.ms, m.fade_in.curve, |k| {
            opacity.InsertKeyFrameWithEasingFunction(k.0, k.1, &k.2)
        })?;
        opacity.SetDuration(span(m.fade_in.ms))?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let from = m.scale_from;
        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        scale.InsertKeyFrame(0.0, vec3(from, from))?;
        insert_curve(compositor, m.scale_in.ms, m.scale_in.curve, |k| {
            let v = from + (1.0 - from) * k.1;
            scale.InsertKeyFrameWithEasingFunction(k.0, vec3(v, v), &k.2)
        })?;
        scale.SetDuration(span(m.scale_in.ms))?;
        self.root.StartAnimation(h!("Scale"), &scale)
    }

    fn open_submenu_anim(&self, c: &Composer, anchor: (f32, f32), slide_x: f32) -> Result<()> {
        let compositor = &c.compositor;
        self.root.SetCenterPoint(Vector3 {
            X: anchor.0,
            Y: anchor.1,
            Z: 0.0,
        })?;
        let ease = compositor.CreateCubicBezierEasingFunction(vec2(0.16, 1.0), vec2(0.3, 1.0))?;

        let opacity = compositor.CreateScalarKeyFrameAnimation()?;
        opacity.InsertKeyFrame(0.0, 0.0)?;
        opacity.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease)?;
        opacity.SetDuration(TimeSpan {
            Duration: 120 * 10_000,
        })?;
        self.root.StartAnimation(h!("Opacity"), &opacity)?;

        let scale = compositor.CreateVector3KeyFrameAnimation()?;
        scale.InsertKeyFrame(
            0.0,
            Vector3 {
                X: 0.965,
                Y: 0.965,
                Z: 1.0,
            },
        )?;
        scale.InsertKeyFrameWithEasingFunction(
            1.0,
            Vector3 {
                X: 1.0,
                Y: 1.0,
                Z: 1.0,
            },
            &ease,
        )?;
        scale.SetDuration(TimeSpan {
            Duration: 160 * 10_000,
        })?;
        self.root.StartAnimation(h!("Scale"), &scale)?;

        let offset = compositor.CreateVector3KeyFrameAnimation()?;
        offset.InsertKeyFrame(
            0.0,
            Vector3 {
                X: slide_x,
                Y: 0.0,
                Z: 0.0,
            },
        )?;
        offset.InsertKeyFrameWithEasingFunction(
            1.0,
            Vector3 {
                X: 0.0,
                Y: 0.0,
                Z: 0.0,
            },
            &ease,
        )?;
        offset.SetDuration(TimeSpan {
            Duration: 160 * 10_000,
        })?;
        self.root.StartAnimation(h!("Offset"), &offset)
    }
}
