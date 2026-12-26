//! Vector icons for the pill header (tabs and gear): drawn from Direct2D lines and primitives with uniform
//! thickness and round caps and joins, so they look bold and clean at small sizes (Windows icon fonts are
//! thin and have no bold weight). Original design on a 24x24 box; clean-room.

use std::f32::consts::{FRAC_PI_4, TAU};

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND,
    D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows_numerics::Vector2;

use crate::ui_util::{push_opacity_in, rounded};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Home,
    Timer,
    Clipboard,
    Shelf,
    System,
    Calendar,
    Gear,
    Play,
    Pause,
    Previous,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
    Lyrics,
}

/// Icon stroke width in 24-box units (multiplied by the size scale).
const STROKE: f32 = 2.1;

fn p(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// Outline points of the gear (8 teeth, 24 box).
fn gear_points() -> Vec<(f32, f32)> {
    let (cx, cy, root, tip) = (12.0f32, 12.0f32, 7.4f32, 9.9f32);
    let mut pts = Vec::with_capacity(32);
    for i in 0..8 {
        let a = i as f32 * FRAC_PI_4;
        for (r, da) in [(root, -0.30f32), (tip, -0.19), (tip, 0.19), (root, 0.30)] {
            let t = (a + da) % TAU;
            pts.push((cx + r * t.cos(), cy + r * t.sin()));
        }
    }
    pts
}

/// Drawing kit: the brush and round stroke style are created once per use.
pub struct Pen<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: &'a ID2D1SolidColorBrush,
    factory: ID2D1Factory,
    stroke: ID2D1StrokeStyle,
}

impl<'a> Pen<'a> {
    pub fn new(dc: &'a ID2D1DeviceContext, brush: &'a ID2D1SolidColorBrush) -> Result<Self> {
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            let factory = dc.GetFactory()?;
            let stroke = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Self {
                dc,
                brush,
                factory,
                stroke,
            })
        }
    }

    /// Draws `icon` centered at (`cx`, `cy`) with side `size`. Brush opacity is applied through one layer,
    /// so overlapping fills and strokes do not darken the result.
    pub fn draw(&self, icon: Icon, cx: f32, cy: f32, size: f32) -> Result<()> {
        // SAFETY: between BeginDraw and EndDraw; the layer is paired with PopLayer.
        unsafe {
            let mut c = self.brush.GetColor();
            let alpha = c.a;
            let layered = alpha < 0.995;
            if layered {
                c.a = 1.0;
                self.brush.SetColor(&c);
                push_opacity_in(
                    self.dc,
                    alpha,
                    D2D_RECT_F {
                        left: cx - size / 2.0 - 2.0,
                        top: cy - size / 2.0 - 2.0,
                        right: cx + size / 2.0 + 2.0,
                        bottom: cy + size / 2.0 + 2.0,
                    },
                );
            }
            let result = self.shape(icon, cx - size / 2.0, cy - size / 2.0, size / 24.0);
            if layered {
                self.dc.PopLayer();
                c.a = alpha;
                self.brush.SetColor(&c);
            }
            result
        }
    }

    unsafe fn line(&self, a: (f32, f32), b: (f32, f32), w: f32) {
        self.dc
            .DrawLine(p(a.0, a.1), p(b.0, b.1), self.brush, w, &self.stroke);
    }

    /// Polygon (points in the 24 box): filled when `fill`, stroked when `w > 0`, closed when `closed`.
    unsafe fn poly(
        &self,
        pts: &[(f32, f32)],
        o: (f32, f32),
        k: f32,
        fill: bool,
        closed: bool,
        w: f32,
    ) -> Result<()> {
        let geo = self.factory.CreatePathGeometry()?;
        let sink = geo.Open()?;
        let v: Vec<Vector2> = pts
            .iter()
            .map(|q| p(o.0 + q.0 * k, o.1 + q.1 * k))
            .collect();
        sink.BeginFigure(
            v[0],
            if fill {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            },
        );
        sink.AddLines(&v[1..]);
        sink.EndFigure(if closed {
            D2D1_FIGURE_END_CLOSED
        } else {
            D2D1_FIGURE_END_OPEN
        });
        sink.Close()?;
        if fill {
            self.dc.FillGeometry(&geo, self.brush, None);
        }
        if w > 0.0 {
            self.dc.DrawGeometry(&geo, self.brush, w, &self.stroke);
        }
        Ok(())
    }

    unsafe fn shape(&self, icon: Icon, ox: f32, oy: f32, k: f32) -> Result<()> {
        let o = (ox, oy);
        let w = STROKE * k;
        let at = |x: f32, y: f32| (ox + x * k, oy + y * k);
        let ring = |x: f32, y: f32, r: f32| D2D1_ELLIPSE {
            point: p(ox + x * k, oy + y * k),
            radiusX: r * k,
            radiusY: r * k,
        };
        match icon {
            Icon::Home => {
                let house = [
                    (12.0, 3.4),
                    (20.6, 11.0),
                    (18.9, 11.0),
                    (18.9, 20.2),
                    (14.3, 20.2),
                    (14.3, 14.8),
                    (9.7, 14.8),
                    (9.7, 20.2),
                    (5.1, 20.2),
                    (5.1, 11.0),
                    (3.4, 11.0),
                ];
                self.poly(&house, o, k, true, true, 1.6 * k)?;
            }
            Icon::Timer => {
                self.dc
                    .DrawEllipse(&ring(12.0, 13.6, 7.7), self.brush, w, &self.stroke);
                self.line(at(9.6, 3.2), at(14.4, 3.2), w);
                self.line(at(12.0, 13.6), at(15.3, 10.2), w);
                self.line(at(18.2, 6.5), at(19.6, 5.1), w);
            }
            Icon::Clipboard => {
                let body = rounded(
                    D2D_RECT_F {
                        left: ox + 5.0 * k,
                        top: oy + 4.6 * k,
                        right: ox + 19.0 * k,
                        bottom: oy + 21.0 * k,
                    },
                    3.0 * k,
                );
                self.dc
                    .DrawRoundedRectangle(&body, self.brush, w, &self.stroke);
                let clip = rounded(
                    D2D_RECT_F {
                        left: ox + 8.4 * k,
                        top: oy + 2.4 * k,
                        right: ox + 15.6 * k,
                        bottom: oy + 6.9 * k,
                    },
                    1.8 * k,
                );
                self.dc.FillRoundedRectangle(&clip, self.brush);
                self.line(at(8.8, 11.4), at(15.2, 11.4), w);
                self.line(at(8.8, 15.6), at(15.2, 15.6), w);
            }
            Icon::Shelf => {
                let tray = [
                    (3.6, 13.0),
                    (6.4, 5.9),
                    (17.6, 5.9),
                    (20.4, 13.0),
                    (20.4, 18.6),
                    (3.6, 18.6),
                ];
                self.poly(&tray, o, k, false, true, w)?;
                let base = [
                    (3.6, 13.0),
                    (8.5, 13.0),
                    (9.5, 15.7),
                    (14.5, 15.7),
                    (15.5, 13.0),
                    (20.4, 13.0),
                    (20.4, 18.6),
                    (3.6, 18.6),
                ];
                self.poly(&base, o, k, true, true, w)?;
            }
            Icon::System => {
                self.poly(
                    &[(4.0, 3.8), (4.0, 20.2), (20.4, 20.2)],
                    o,
                    k,
                    false,
                    false,
                    w,
                )?;
                self.poly(
                    &[(7.8, 15.6), (11.2, 11.4), (14.2, 14.0), (19.2, 7.6)],
                    o,
                    k,
                    false,
                    false,
                    w,
                )?;
            }
            Icon::Calendar => {
                let body = rounded(
                    D2D_RECT_F {
                        left: ox + 3.8 * k,
                        top: oy + 5.2 * k,
                        right: ox + 20.2 * k,
                        bottom: oy + 20.4 * k,
                    },
                    3.4 * k,
                );
                self.dc
                    .DrawRoundedRectangle(&body, self.brush, w, &self.stroke);
                self.line(at(3.8, 10.4), at(20.2, 10.4), w);
                self.line(at(8.2, 3.0), at(8.2, 7.0), w);
                self.line(at(15.8, 3.0), at(15.8, 7.0), w);
                for (x, y) in [
                    (8.2, 14.4),
                    (12.0, 14.4),
                    (15.8, 14.4),
                    (8.2, 17.6),
                    (12.0, 17.6),
                ] {
                    self.dc.FillEllipse(&ring(x, y, 1.15), self.brush);
                }
            }
            Icon::Play => {
                let tri = [(7.2, 5.0), (19.2, 12.0), (7.2, 19.0)];
                self.poly(&tri, o, k, true, true, 2.4 * k)?;
            }
            Icon::Pause => {
                for x in [5.6, 13.6] {
                    let bar = rounded(
                        D2D_RECT_F {
                            left: ox + x * k,
                            top: oy + 4.6 * k,
                            right: ox + (x + 4.8) * k,
                            bottom: oy + 19.4 * k,
                        },
                        1.9 * k,
                    );
                    self.dc.FillRoundedRectangle(&bar, self.brush);
                }
            }
            Icon::Previous | Icon::Next => {
                let flip = icon == Icon::Next;
                let x = |v: f32| if flip { 24.0 - v } else { v };
                for dx in [0.0f32, 8.6] {
                    let tri = [
                        (x(11.6 + dx), 7.0),
                        (x(3.6 + dx), 12.0),
                        (x(11.6 + dx), 17.0),
                    ];
                    self.poly(&tri, o, k, true, true, 1.8 * k)?;
                }
            }
            Icon::Shuffle => {
                let sw = 2.2 * k;
                self.poly(
                    &[(3.4, 7.0), (8.0, 7.0), (15.4, 17.0), (18.4, 17.0)],
                    o,
                    k,
                    false,
                    false,
                    sw,
                )?;
                self.poly(
                    &[(3.4, 17.0), (8.0, 17.0), (10.5, 13.6)],
                    o,
                    k,
                    false,
                    false,
                    sw,
                )?;
                self.poly(
                    &[(13.0, 10.4), (15.4, 7.0), (18.4, 7.0)],
                    o,
                    k,
                    false,
                    false,
                    sw,
                )?;
                for y in [7.0, 17.0] {
                    let head = [(18.0, y - 3.2), (22.2, y), (18.0, y + 3.2)];
                    self.poly(&head, o, k, true, true, 1.0 * k)?;
                }
            }
            Icon::Repeat | Icon::RepeatOne => {
                let sw = 2.2 * k;
                self.poly(
                    &[(4.4, 12.6), (4.4, 8.6), (16.6, 8.6)],
                    o,
                    k,
                    false,
                    false,
                    sw,
                )?;
                self.poly(
                    &[(19.6, 11.4), (19.6, 15.4), (7.4, 15.4)],
                    o,
                    k,
                    false,
                    false,
                    sw,
                )?;
                self.poly(
                    &[(16.2, 5.2), (20.6, 8.6), (16.2, 12.0)],
                    o,
                    k,
                    true,
                    true,
                    1.0 * k,
                )?;
                self.poly(
                    &[(7.8, 12.0), (3.4, 15.4), (7.8, 18.8)],
                    o,
                    k,
                    true,
                    true,
                    1.0 * k,
                )?;
                if icon == Icon::RepeatOne {
                    self.poly(
                        &[(10.6, 10.9), (12.4, 9.9), (12.4, 14.1)],
                        o,
                        k,
                        false,
                        false,
                        1.6 * k,
                    )?;
                }
            }
            Icon::Lyrics => {
                let bubble = rounded(
                    D2D_RECT_F {
                        left: ox + 3.6 * k,
                        top: oy + 4.0 * k,
                        right: ox + 20.4 * k,
                        bottom: oy + 17.0 * k,
                    },
                    3.6 * k,
                );
                self.dc
                    .DrawRoundedRectangle(&bubble, self.brush, w, &self.stroke);
                self.poly(
                    &[(8.0, 16.0), (8.0, 20.6), (13.4, 16.0)],
                    o,
                    k,
                    true,
                    true,
                    1.6 * k,
                )?;
                self.line(at(8.2, 9.2), at(15.8, 9.2), 1.8 * k);
                self.line(at(8.2, 12.6), at(13.2, 12.6), 1.8 * k);
            }
            Icon::Gear => {
                self.poly(&gear_points(), o, k, false, true, 1.8 * k)?;
                self.dc
                    .DrawEllipse(&ring(12.0, 12.0, 3.2), self.brush, 1.8 * k, &self.stroke);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gear_has_eight_teeth_inside_the_box() {
        let pts = gear_points();
        assert_eq!(pts.len(), 32);
        assert!(pts
            .iter()
            .all(|&(x, y)| (1.0..=23.0).contains(&x) && (1.0..=23.0).contains(&y)));
    }
}
