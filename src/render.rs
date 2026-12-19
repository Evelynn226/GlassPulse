use crate::config::Config;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
    core::*,
};
use windows_numerics::Vector2;

fn color(s: &str, a: f32) -> D2D1_COLOR_F {
    let n = u32::from_str_radix(&s[1..], 16).unwrap_or(0);
    let channel = |shift: u32| ((n >> shift) & 255) as f32 / 255.;
    D2D1_COLOR_F {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a,
    }
}
pub struct Painter {
    dev: IDCompositionDevice,
    _target: IDCompositionTarget,
    visual: IDCompositionVisual,
    factory: ID2D1Factory,
    write: IDWriteFactory,
    surface: Option<IDCompositionSurface>,
    size: (i32, i32),
}
struct Text {
    layout: IDWriteTextLayout,
    width: f32,
    height: f32,
}
pub struct Plan {
    pub w: i32,
    pub h: i32,
    em: f32,
    dpi: f32,
    widths: [f32; 3],
    labels: Vec<Text>,
    icons: Vec<Option<Text>>,
    value_width: [f32; 3],
    format: IDWriteTextFormat,
}
impl Plan {
    pub fn dpi(&self) -> f32 {
        self.dpi
    }
}
impl Painter {
    pub unsafe fn new(hwnd: HWND) -> Result<Self> {
        let mut device = None;
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            if D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .is_ok()
            {
                break;
            }
        }
        let dxgi: IDXGIDevice = device.ok_or(Error::from(E_FAIL))?.cast()?;
        let dev: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let target = dev.CreateTargetForHwnd(hwnd, true)?;
        let visual = dev.CreateVisual()?;
        target.SetRoot(&visual)?;
        Ok(Self {
            dev,
            _target: target,
            visual,
            factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            surface: None,
            size: (0, 0),
        })
    }
    pub unsafe fn fonts(&self) -> Result<Vec<String>> {
        let mut fonts = None;
        self.write.GetSystemFontCollection(&mut fonts, false)?;
        let fonts = fonts.ok_or(Error::from(E_FAIL))?;
        let mut names = Vec::new();
        for i in 0..fonts.GetFontFamilyCount() {
            let family = fonts.GetFontFamily(i)?.GetFamilyNames()?;
            let mut s = vec![0; family.GetStringLength(0)? as usize + 1];
            family.GetString(0, &mut s)?;
            s.pop();
            names.push(String::from_utf16_lossy(&s));
        }
        names.sort_unstable();
        names.dedup();
        Ok(names)
    }
    unsafe fn text(&self, s: &str, f: &IDWriteTextFormat) -> Result<Text> {
        let layout =
            self.write
                .CreateTextLayout(&s.encode_utf16().collect::<Vec<_>>(), f, 32768., 4096.)?;
        let mut m = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut m)?;
        Ok(Text {
            layout,
            width: m.widthIncludingTrailingWhitespace,
            height: m.height,
        })
    }
    pub unsafe fn plan(&self, c: &Config, dpi: f32) -> Result<Plan> {
        let em = c.size as f32 * dpi * c.scale as f32 / 100.;
        let font = HSTRING::from(&c.font);
        let f = self.write.CreateTextFormat(
            &font,
            None,
            if c.bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            em,
            w!("zh-CN"),
        )?;
        let mut widths = [0f32; 3];
        let mut value_width = [0f32; 3];
        let mut labels = Vec::new();
        let mut icons = Vec::new();
        let mut row = em * 1.38;
        for (i, example) in [
            "100.0%", "100.0°C", "88.8GB", "100.0%", "100.0°C", "88.88GB",
        ]
        .into_iter()
        .enumerate()
        {
            let label = self.text(&c.labels[i], &f)?;
            row = row.max(label.height);
            let icon = if c.icons[i].is_empty() {
                None
            } else {
                Some(self.text(&c.icons[i], &f)?)
            };
            let lead = icon.as_ref().map_or(0., |t| t.width + em * 0.27);
            widths[i % 3] = widths[i % 3].max(lead + label.width);
            value_width[i % 3] = value_width[i % 3].max(self.text(example, &f)?.width);
            labels.push(label);
            icons.push(icon);
        }
        for j in 0..3 {
            widths[j] += value_width[j] + em * 0.42;
        }
        let w = (widths.iter().sum::<f32>() + em * 4.55).ceil() as i32;
        let h = (row * 2. + em * 1.08).ceil() as i32;
        let max_width = GetSystemMetrics(SM_CXVIRTUALSCREEN).clamp(1024, 8192);
        if w > max_width && dpi > 0.01 {
            return self.plan(c, dpi * (max_width - 2) as f32 / w as f32);
        }
        Ok(Plan {
            w,
            h,
            em,
            dpi,
            widths,
            labels,
            icons,
            value_width,
            format: f,
        })
    }
    pub unsafe fn paint(
        &mut self,
        c: &Config,
        p: &Plan,
        values: [String; 6],
        glass: bool,
    ) -> Result<()> {
        if self.size != (p.w, p.h) || self.surface.is_none() {
            let surface = self.dev.CreateSurface(
                p.w as u32,
                p.h as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_ALPHA_MODE_PREMULTIPLIED,
            )?;
            self.visual.SetContent(&surface)?;
            self.surface = Some(surface);
            self.size = (p.w, p.h)
        }
        let surface = self.surface.as_ref().ok_or(Error::from(E_FAIL))?;
        let mut offset = POINT::default();
        let dx: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
        let result = self.draw(&dx, offset, c, p, values, glass);
        surface.EndDraw()?;
        result?;
        self.dev.Commit()
    }
    unsafe fn draw(
        &self,
        dx: &IDXGISurface,
        offset: POINT,
        c: &Config,
        p: &Plan,
        values: [String; 6],
        glass: bool,
    ) -> Result<()> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
            ..Default::default()
        };
        let rt = self.factory.CreateDxgiSurfaceRenderTarget(dx, &props)?;
        let (x, y) = (offset.x as f32, offset.y as f32);
        let (w, h, e) = (p.w as f32, p.h as f32, p.em);
        let r = (c.radius as f32 * e / c.size as f32).min(h / 2.);
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let rounded = D2D1_ROUNDED_RECT {
            rect,
            radiusX: r,
            radiusY: r,
        };
        let alpha = c.opacity as f32 / 100.;
        let wash = rt.CreateSolidColorBrush(
            &color(
                &c.wash,
                if glass || !c.glass {
                    alpha
                } else {
                    alpha.max(0.82)
                },
            ),
            None,
        )?;
        let line = rt.CreateSolidColorBrush(&color("#FFFFFF", 0.18), None)?;
        let label = rt.CreateSolidColorBrush(&color(&c.label, 1.), None)?;
        let accent = rt.CreateSolidColorBrush(&color(&c.accent, 1.), None)?;
        let shadow = rt.CreateSolidColorBrush(&color("#000000", 0.40), None)?;
        let mut texts = Vec::new();
        for v in values {
            texts.push(self.text(&v, &p.format)?);
        }
        rt.BeginDraw();
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        rt.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED);
        rt.Clear(None);
        rt.FillRoundedRectangle(&rounded, &wash);
        if !glass && c.rim > 0 {
            rt.DrawRoundedRectangle(&rounded, &line, (e / 14.).max(1.), None);
        }
        let mut left = x + e * 1.025;
        for col in 0..3 {
            if col != 0 {
                let mid = (left - e * 0.625).round() + 0.5;
                rt.DrawLine(
                    Vector2 {
                        X: mid,
                        Y: y + h * 0.245,
                    },
                    Vector2 {
                        X: mid,
                        Y: y + h * 0.755,
                    },
                    &line,
                    (e / 21.).max(1.),
                    None,
                );
            }
            for row in 0..2 {
                let i = col + 3 * row;
                let cy = y + h / 2. + (row as f32 - 0.5) * (h - e * 0.95) / 2.;
                let draw = |text: &Text, at: f32, brush: &ID2D1SolidColorBrush| {
                    let pt = Vector2 {
                        X: at.round(),
                        Y: (cy - text.height / 2.).round(),
                    };
                    rt.DrawTextLayout(
                        Vector2 {
                            X: pt.X,
                            Y: pt.Y + (e * 0.06).max(1.),
                        },
                        &text.layout,
                        &shadow,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                    rt.DrawTextLayout(
                        pt,
                        &text.layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                };
                let mut at = left;
                if let Some(t) = &p.icons[i] {
                    draw(t, at, &accent);
                    at += t.width + e * 0.27;
                }
                draw(&p.labels[i], at, &label);
                let val = &texts[i];
                let start = left + p.widths[col] - p.value_width[col];
                draw(val, start, &accent);
            }
            left += p.widths[col] + e * 1.25;
        }
        rt.PopAxisAlignedClip();
        rt.EndDraw(None, None)
    }
}
