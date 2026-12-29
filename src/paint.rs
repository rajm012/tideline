//! A thin layer over Direct2D and DirectWrite. All coordinates are logical pixels.
use std::collections::HashMap;
use windows::core::*;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::Vector2;

#[derive(Clone, Copy)]
pub struct Rgba(pub u32, pub f32);

impl Rgba {
    pub fn alpha(self, a: f32) -> Self {
        Self(self.0, self.1 * a)
    }
    fn d2d(self) -> D2D1_COLOR_F {
        let c = |s: u32| ((self.0 >> s) & 255) as f32 / 255.0;
        D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a: self.1 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    /// Bahnschrift, the DIN gauge lettering that ships with Windows: figures only.
    Figure,
    Text,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn has(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.x + self.w && p.1 >= self.y && p.1 < self.y + self.h
    }
    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

type Laid = (IDWriteTextLayout, f32, f32);

pub struct Kit {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    formats: HashMap<(Face, u32, i32), IDWriteTextFormat>,
    layouts: HashMap<(String, Face, u32, i32), Laid>,
}

impl Kit {
    pub fn new() -> Result<Self> {
        unsafe {
            Ok(Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                formats: HashMap::new(),
                layouts: HashMap::new(),
            })
        }
    }

    pub fn target(&self, hwnd: HWND, w: i32, h: i32, scale: f32, software: bool) -> Result<Target> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: if software { D2D1_RENDER_TARGET_TYPE_SOFTWARE } else { D2D1_RENDER_TARGET_TYPE_DEFAULT },
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: w as u32, height: h as u32 },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        unsafe {
            let rt = self.d2d.CreateHwndRenderTarget(&props, &hwnd_props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&Rgba(0, 1.0).d2d(), None)?;
            Ok(Target { rt, brush })
        }
    }

    fn format(&mut self, face: Face, size: f32, weight: i32) -> Result<IDWriteTextFormat> {
        let key = (face, (size * 10.0) as u32, weight);
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let family = match face {
            Face::Figure => w!("Bahnschrift"),
            Face::Text => w!("Segoe UI Variable Text"),
        };
        let f = unsafe {
            let f = self.dw.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.insert(key, f.clone());
        Ok(f)
    }

    /// Laid-out text with its width and baseline. Most text is the same from
    /// one frame to the next, so layouts are kept until too many pile up.
    fn layout(&mut self, s: &str, face: Face, size: f32, weight: i32) -> Result<Laid> {
        let key = (s.to_owned(), face, (size * 10.0) as u32, weight);
        if let Some(l) = self.layouts.get(&key) {
            return Ok(l.clone());
        }
        let f = self.format(face, size, weight)?;
        let utf16: Vec<u16> = s.encode_utf16().collect();
        let laid = unsafe {
            let l = self.dw.CreateTextLayout(&utf16, &f, 4000.0, 400.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            let (mut lines, mut n) = ([DWRITE_LINE_METRICS::default(); 1], 0);
            l.GetLineMetrics(Some(&mut lines), &mut n)?;
            (l, m.widthIncludingTrailingWhitespace, lines[0].baseline)
        };
        if self.layouts.len() > 200 {
            self.layouts.clear();
        }
        self.layouts.insert(key, laid.clone());
        Ok(laid)
    }
}

pub struct Target {
    rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
}

/// One frame being drawn.
pub struct Canvas<'a> {
    kit: &'a mut Kit,
    t: &'a Target,
}

fn v(p: (f32, f32)) -> Vector2 {
    Vector2 { X: p.0, Y: p.1 }
}

impl<'a> Canvas<'a> {
    pub fn begin(kit: &'a mut Kit, t: &'a Target) -> Self {
        unsafe { t.rt.BeginDraw() };
        Self { kit, t }
    }

    /// Fails when the graphics device was lost; the caller then rebuilds the target.
    pub fn end(self) -> Result<()> {
        unsafe { self.t.rt.EndDraw(None, None) }
    }

    fn ink(&self, c: Rgba) -> &ID2D1SolidColorBrush {
        unsafe { self.t.brush.SetColor(&c.d2d()) };
        &self.t.brush
    }

    pub fn rect(&self, r: Rect, c: Rgba) {
        unsafe { self.t.rt.FillRectangle(&r.d2d(), self.ink(c)) }
    }

    pub fn round(&self, r: Rect, radius: f32, c: Rgba) {
        let r = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.t.rt.FillRoundedRectangle(&r, self.ink(c)) }
    }

    pub fn outline(&self, r: Rect, radius: f32, width: f32, c: Rgba) {
        let r = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.t.rt.DrawRoundedRectangle(&r, self.ink(c), width, None) }
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, c: Rgba) {
        unsafe { self.t.rt.DrawLine(v(a), v(b), self.ink(c), width, None) }
    }

    pub fn dot(&self, p: (f32, f32), r: f32, c: Rgba) {
        let e = D2D1_ELLIPSE { point: v(p), radiusX: r, radiusY: r };
        unsafe { self.t.rt.FillEllipse(&e, self.ink(c)) }
    }

    pub fn clip(&self, r: Rect, f: impl FnOnce()) {
        unsafe {
            self.t.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
            f();
            self.t.rt.PopAxisAlignedClip();
        }
    }

    fn gradient(&self, y0: f32, y1: f32, a: Rgba, b: Rgba) -> Result<ID2D1LinearGradientBrush> {
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: a.d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: b.d2d() },
        ];
        let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v((0.0, y0)), endPoint: v((0.0, y1)) };
        unsafe {
            let s = self.t.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
            self.t.rt.CreateLinearGradientBrush(&p, None, &s)
        }
    }

    pub fn shade(&self, r: Rect, top: Rgba, bottom: Rgba) {
        if let Ok(b) = self.gradient(r.y, r.y + r.h, top, bottom) {
            unsafe { self.t.rt.FillRectangle(&r.d2d(), &b) }
        }
    }

    pub fn polygon(&self, pts: &[(f32, f32)], c: Rgba) {
        let draw = || -> Result<()> {
            unsafe {
                let g = self.kit.d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                s.BeginFigure(v(pts[0]), D2D1_FIGURE_BEGIN_FILLED);
                pts[1..].iter().for_each(|p| s.AddLine(v(*p)));
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.Close()?;
                self.t.rt.FillGeometry(&g, self.ink(c), None);
            }
            Ok(())
        };
        let _ = draw();
    }

    /// Smooth curve through `pts`, filled to `base`, with an optional line on top.
    /// Control points sit level with their data points, so the curve never overshoots.
    pub fn wave(&self, pts: &[(f32, f32)], base: f32, tip: f32, near: Rgba, far: Rgba, line: Option<(f32, Rgba)>) {
        if pts.len() < 2 {
            return;
        }
        let path = |closed: bool| -> Result<ID2D1PathGeometry> {
            unsafe {
                let g = self.kit.d2d.CreatePathGeometry()?;
                let s = g.Open()?;
                let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
                s.BeginFigure(v(pts[0]), begin);
                for w in pts.windows(2) {
                    if line.is_none() {
                        s.AddLine(v(w[1]));
                        continue;
                    }
                    let mx = (w[0].0 + w[1].0) / 2.0;
                    s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v((mx, w[0].1)), point2: v((mx, w[1].1)), point3: v(w[1]) });
                }
                if closed {
                    s.AddLine(v((pts[pts.len() - 1].0, base)));
                    s.AddLine(v((pts[0].0, base)));
                }
                s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                s.Close()?;
                Ok(g)
            }
        };
        let (y0, y1, a, b) = if tip < base { (tip, base, far, near) } else { (base, tip, near, far) };
        if let (Ok(g), Ok(brush)) = (path(true), self.gradient(y0, y1, a, b)) {
            unsafe { self.t.rt.FillGeometry(&g, &brush, None) }
        }
        if let (Some((width, c)), Ok(g)) = (line, path(false)) {
            unsafe { self.t.rt.DrawGeometry(&g, self.ink(c), width, None) }
        }
    }

    /// Draws one line of text with its baseline at `at.1` and returns its width.
    pub fn text(&mut self, s: &str, at: (f32, f32), face: Face, size: f32, weight: i32, align: Align, c: Rgba) -> f32 {
        let Ok((layout, w, baseline)) = self.kit.layout(s, face, size, weight) else { return 0.0 };
        let x = match align {
            Align::Left => at.0,
            Align::Right => at.0 - w,
        };
        unsafe { self.t.rt.DrawTextLayout(v((x, at.1 - baseline)), &layout, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_NONE) };
        w
    }
}
