use super::*;
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use std::num::NonZeroIsize;
use wry::{WebContext, WebView, WebViewBuilder};
struct Host(HWND);
impl HasWindowHandle for Host {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        let handle = NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?;
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(handle)))
        })
    }
}
pub struct Panel {
    pub hwnd: HWND,
    web: WebView,
    _ctx: WebContext,
}
fn bounds(hwnd: HWND) -> wry::Rect {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
        size: wry::dpi::PhysicalSize::new(r.right.max(1) as u32, r.bottom.max(1) as u32).into(),
    }
}
impl Panel {
    pub unsafe fn open(
        owner: HWND,
        c: &Config,
        fonts: Vec<String>,
    ) -> std::result::Result<Self, String> {
        let dpi = GetDpiForWindow(owner) as f32 / 96.;
        let area = monitor(owner).rcWork;
        let w = ((660. * dpi) as i32).min(area.right - area.left);
        let h = ((716. * dpi) as i32).min(area.bottom - area.top);
        let x = area.left + (area.right - area.left - w) / 2;
        let y = area.top + (area.bottom - area.top - h) / 2;
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            PANEL,
            w!("GlassPulse  ·  浮窗设置"),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let dark = 1i32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as _,
            4,
        );
        let mut ctx = WebContext::new(Some(config::dir().join("WebView")));
        let data = serde_json::json!({"cfg":c,"fonts":fonts,"defaults":Config::default()});
        let init = format!("window.initial={};", data);
        let web = WebViewBuilder::new_with_web_context(&mut ctx)
            .with_bounds(bounds(hwnd))
            .with_background_color((18, 21, 27, 255))
            .with_initialization_script(init)
            .with_html(include_str!("settings.html"))
            .with_ipc_handler(move |req| {
                enqueue(Event::Ipc(req.into_body()));
                let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            })
            .with_navigation_handler(|url| {
                url == "about:blank" || url.starts_with("data:text/html")
            })
            .build_as_child(&Host(hwnd))
            .map_err(|e| {
                let _ = DestroyWindow(hwnd);
                e.to_string()
            })?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Ok(Self {
            hwnd,
            web,
            _ctx: ctx,
        })
    }
    pub fn resize(&self) {
        let _ = self.web.set_bounds(bounds(self.hwnd));
    }
    pub fn send(&self, name: &str, v: serde_json::Value) {
        let _ = self.web.evaluate_script(&format!("window.{name}?.({v})"));
    }
}
