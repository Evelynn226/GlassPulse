#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod config;
mod dock;
mod render;
mod scheduler;
mod sensors;
mod settings;
mod temperature;
use config::Config;
use render::{Painter, Plan};
use sensors::Sample;
use settings::Panel;
use std::{
    cell::RefCell,
    collections::VecDeque,
    mem::size_of,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, Result, w},
};
const CLASS: PCWSTR = w!("GlassPulse.Widget");
const PANEL: PCWSTR = w!("GlassPulse.Settings");
const TRAY: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2;
const TIMER: usize = 101;
enum Event {
    Tick,
    LayerChange,
    Settings,
    ClosePanel,
    PanelResize,
    Menu,
    Quit,
    Ipc(String),
    Temp(usize),
    StartDrag,
    Move,
    StopDrag,
    Wheel(i32),
    Display,
    TrayRestore,
}
thread_local! {
    static QUEUE:RefCell<VecDeque<Event>>=const{RefCell::new(VecDeque::new())};
    static CREATED:u32=unsafe{RegisterWindowMessageW(w!("TaskbarCreated"))};
}
fn enqueue(e: Event) {
    QUEUE.with_borrow_mut(|q| q.push_back(e));
}
unsafe fn instance() -> HINSTANCE {
    HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0)
}
unsafe fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    p
}
unsafe fn monitor(h: HWND) -> MONITORINFO {
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
    mi
}
unsafe fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = GetWindowRect(h, &mut r);
    r
}
fn covers(r: RECT, m: RECT) -> bool {
    r.left <= m.left + 1 && r.top <= m.top + 1 && r.bottom >= m.bottom - 1 && r.right >= m.right - 1
}
unsafe fn fullscreen(hwnd: HWND) -> bool {
    let h = GetForegroundWindow();
    if h.0.is_null()
        || h == hwnd
        || h == GetShellWindow()
        || !IsWindowVisible(h).as_bool()
        || IsIconic(h).as_bool()
    {
        return false;
    }
    let mut name = [0u16; 128];
    let n = GetClassNameW(h, &mut name) as usize;
    let class = String::from_utf16_lossy(&name[..n]);
    if matches!(
        class.as_ref(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "GlassPulse.Settings"
    ) || class.starts_with("rustyfiles.Dock")
    {
        return false;
    }
    let mut r = RECT::default();
    if GetClientRect(h, &mut r).is_err() {
        return false;
    }
    let mut origin = POINT::default();
    if !ClientToScreen(h, &mut origin).as_bool() {
        return false;
    }
    r.left = origin.x;
    r.right += origin.x;
    r.top = origin.y;
    r.bottom += origin.y;
    covers(r, monitor(hwnd).rcMonitor) && !(class == "Zed::Window" && dock::is_dock_host(h))
}
unsafe extern "system" fn panel_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CLOSE => {
            enqueue(Event::ClosePanel);
            return LRESULT(0);
        }
        WM_SIZE => enqueue(Event::PanelResize),
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(l.0 as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT {
                x: (GetDpiForWindow(h) * 495 / 96) as i32,
                y: (GetDpiForWindow(h) * 395 / 96) as i32,
            };
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CLOSE => enqueue(Event::Quit),
        WM_TIMER if w.0 == TIMER => enqueue(Event::Tick),
        dock::CHECK => enqueue(Event::LayerChange),
        WM_LBUTTONDOWN => enqueue(Event::StartDrag),
        WM_MOUSEMOVE if w.0 & 1 != 0 => enqueue(Event::Move),
        WM_LBUTTONUP | WM_CAPTURECHANGED => enqueue(Event::StopDrag),
        WM_RBUTTONUP => enqueue(Event::Menu),
        WM_LBUTTONDBLCLK | OPEN => enqueue(Event::Settings),
        WM_MOUSEWHEEL => enqueue(Event::Wheel((w.0 >> 16) as i16 as i32)),
        WM_DISPLAYCHANGE | WM_DPICHANGED => enqueue(Event::Display),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => return LRESULT(1),
        TRAY => match l.0 as u32 {
            WM_RBUTTONUP => enqueue(Event::Menu),
            WM_LBUTTONUP => enqueue(Event::Settings),
            _ => {}
        },
        sensors::SENSOR => enqueue(Event::Temp(w.0)),
        _ if m != 0 && CREATED.with(|v| *v) == m => enqueue(Event::TrayRestore),
        _ => return DefWindowProcW(h, m, w, l),
    }
    LRESULT(0)
}
unsafe fn icon() -> HICON {
    LoadIconW(Some(instance()), PCWSTR(1 as _))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default()
}
unsafe fn tray(h: HWND, action: NOTIFY_ICON_MESSAGE) {
    let mut n = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: icon(),
        ..Default::default()
    };
    for (d, s) in n
        .szTip
        .iter_mut()
        .zip("GlassPulse · 性能监控　单击设置".encode_utf16())
    {
        *d = s
    }
    let _ = Shell_NotifyIconW(action, &n);
}
struct App {
    hwnd: HWND,
    dock: dock::Watch,
    cfg: Config,
    painter: Painter,
    plan: Plan,
    dpi: f32,
    panel: Option<Panel>,
    rx: mpsc::Receiver<Sample>,
    sample: Sample,
    elevated: Option<(Instant, f64)>,
    sensor_msg: String,
    reader_installed: bool,
    setup: Option<scheduler::Setup>,
    reader_retry: Instant,
    drag: Option<(i32, i32)>,
    hidden: bool,
    running: bool,
    store_at: Option<Instant>,
    wheel: i32,
}
unsafe fn window_layer(hwnd: HWND, topmost: bool) -> Result<()> {
    // Stay in the ordinary window band when unpinned. HWND_BOTTOM could put
    // the widget under a desktop wallpaper or the shell's desktop host.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let layer = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    SetWindowPos(hwnd, Some(layer), 0, 0, 0, 0, flags)?;
    if !topmost {
        let active = GetForegroundWindow();
        if !active.0.is_null()
            && active != hwnd
            && active != GetShellWindow()
            && GetWindowLongW(active, GWL_EXSTYLE) as u32 & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW).0
                == 0
            && GetWindowLongW(active, GWL_STYLE) as u32 & WS_CAPTION.0 != 0
        {
            let _ = SetWindowPos(hwnd, Some(active), 0, 0, 0, 0, flags);
        }
    }
    Ok(())
}
impl App {
    unsafe fn set_layer(&mut self) -> Result<()> {
        self.dock.enable(self.hwnd, self.cfg.topmost);
        window_layer(self.hwnd, self.cfg.topmost)
    }
    unsafe fn maintain_layer(&mut self) {
        if self.cfg.topmost && !self.hidden {
            self.dock.repair(self.hwnd);
        }
    }
    unsafe fn place(&self) {
        let (w, h) = (self.plan.w, self.plan.h);
        let (x, y) = self.cfg.pos.unwrap_or_else(|| {
            let width = GetSystemMetrics(SM_CXSCREEN);
            (
                (width as f32 * 0.347).round() as i32 - w / 2,
                (14. * self.dpi).round() as i32,
            )
        });
        let mut r = RECT {
            left: x,
            top: y,
            right: x.saturating_add(w),
            bottom: y.saturating_add(h),
        };
        if MonitorFromRect(&r, MONITOR_DEFAULTTONULL).0.is_null() {
            r.left = (GetSystemMetrics(SM_CXSCREEN) - w) / 2;
            r.top = 20;
        }
        let _ = SetWindowPos(
            self.hwnd,
            None,
            r.left,
            r.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    fn values(&self) -> Sample {
        let mut sample = self.sample;
        if let Some((time, t)) = self.elevated
            && time.elapsed() < Duration::from_secs(4)
        {
            sample.temp = Some(t)
        }
        sample
    }
    fn message(&self, msg: &str) {
        if let Some(p) = &self.panel {
            p.send("notice", msg.into())
        }
    }
    fn sync(&self) {
        if let Some(p) = &self.panel {
            p.send("sync", serde_json::json!(self.cfg))
        }
    }
    fn status(&self) {
        if let Some(p) = &self.panel {
            let v = self.values();
            let glass = match rf_glass::state(self.hwnd.0 as isize) {
                rf_glass::GlassState::Running => "rf-glass 运行中".to_owned(),
                rf_glass::GlassState::Failed(e) => format!("玻璃不可用，已使用纯色背景。{e}"),
                rf_glass::GlassState::Starting => "玻璃启动中".into(),
                _ => "玻璃已关闭".into(),
            };
            p.send("statusUpdate",serde_json::json!({"values":v.values(),"glass":glass,"temp":v.temp.is_some(),"msg":self.sensor_msg,"gpu":v.gpu.is_some(),
                "installed":self.reader_installed,"busy":self.setup.is_some()}));
        }
    }
    unsafe fn paint(&mut self) -> Result<()> {
        self.running = rf_glass::state(self.hwnd.0 as isize) == rf_glass::GlassState::Running;
        let values = self.values().values();
        self.painter
            .paint(&self.cfg, &self.plan, values, self.running)
    }
    unsafe fn layout(&mut self) -> Result<()> {
        self.dpi = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.;
        self.plan = self.painter.plan(&self.cfg, self.dpi)?;
        self.place();
        self.cfg.apply_glass(self.hwnd.0 as isize, self.plan.dpi());
        self.paint()
    }
    fn save_later(&mut self) {
        self.store_at = Some(Instant::now() + Duration::from_millis(350))
    }
    fn save(&mut self) {
        if self.store_at.take().is_some() && self.cfg.save().is_err() {
            self.message("无法保存到本地配置目录")
        }
    }
    unsafe fn tick(&mut self) -> Result<()> {
        if let Some(success) = self.setup.as_ref().and_then(|s| s.finished()) {
            self.setup = None;
            self.reader_installed = scheduler::installed();
            if success {
                self.sensor_msg.clear();
                self.elevated = None;
                if self.reader_installed {
                    self.start_reader();
                }
            } else {
                self.sensor_msg = "温度授权未更改".into();
            }
            self.status();
        }
        if self.reader_installed
            && self.setup.is_none()
            && self.values().temp.is_none()
            && Instant::now() >= self.reader_retry
        {
            self.start_reader();
        }
        if self.store_at.is_some_and(|t| Instant::now() >= t) {
            self.save()
        }
        let hide = self.cfg.hide && self.drag.is_none() && fullscreen(self.hwnd);
        let mut dirty = false;
        if hide != self.hidden {
            self.hidden = hide;
            let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            if !hide {
                self.set_layer()?;
                rf_glass::shown(self.hwnd.0 as isize);
                dirty = true
            }
        }
        if let Some(s) = self.rx.try_iter().last() {
            self.sample = s;
            self.status();
            dirty = true
        }
        // This also catches missed WinEvents, a restarted Dock and display changes.
        self.maintain_layer();
        let running = rf_glass::state(self.hwnd.0 as isize) == rf_glass::GlassState::Running;
        if !hide && (dirty || running != self.running) {
            self.paint()?
        }
        Ok(())
    }
    unsafe fn start_reader(&mut self) {
        self.reader_retry = Instant::now() + Duration::from_secs(20);
        self.sensor_msg = match scheduler::connect() {
            Ok(true) => "正在连接温度采集程序…".into(),
            Ok(false) => "未找到采集任务，请撤销并重新授权".into(),
            Err(e) => format!("采集任务启动失败（{}）", e.code()),
        };
    }
    unsafe fn change_reader(&mut self, enable: bool) {
        if self.setup.is_some() || enable == self.reader_installed {
            return;
        }
        let owner = self.panel.as_ref().map_or(self.hwnd, |p| p.hwnd);
        match scheduler::Setup::request(owner, enable) {
            Ok(handle) => self.setup = Some(handle),
            Err(_) => self.sensor_msg = "未完成 Windows 确认，温度授权未更改".into(),
        }
        self.status();
    }
    unsafe fn authorize(&mut self) {
        if self.values().temp.is_some() {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let args = HSTRING::from(format!(
                "--sensor {} {}",
                self.hwnd.0 as isize,
                std::process::id()
            ));
            let ok = ShellExecuteW(
                Some(self.hwnd),
                w!("runas"),
                &HSTRING::from(exe.as_os_str()),
                &args,
                None,
                SW_HIDE,
            )
            .0 as usize
                > 32;
            self.sensor_msg = if ok {
                "正在连接 PawnIO…"
            } else {
                "未授权，温度暂不可用"
            }
            .into();
            self.status()
        }
    }
    unsafe fn ipc(&mut self, s: String) -> Result<()> {
        match s.as_str() {
            "ready" => {
                self.sync();
                self.status()
            }
            "position" => {
                self.cfg.pos = None;
                self.layout()?;
                self.save_later();
                self.sync()
            }
            "sensor" => self.authorize(),
            "enableReader" => self.change_reader(true),
            "removeReader" => self.change_reader(false),
            "close" => enqueue(Event::ClosePanel),
            _ => {
                if let Ok(mut c) = serde_json::from_str::<Config>(&s) {
                    c.pos = self.cfg.pos;
                    c.normalize();
                    if c.startup != self.cfg.startup && config::startup(c.startup).is_err() {
                        c.startup = self.cfg.startup;
                        self.message("无法修改开机启动项");
                        if let Some(p) = &self.panel {
                            p.send("sync", serde_json::json!(c))
                        }
                    }
                    if self.cfg != c {
                        let changed_layer = c.topmost != self.cfg.topmost;
                        self.cfg = c;
                        if changed_layer {
                            self.set_layer()?;
                        }
                        self.layout()?;
                        self.save_later()
                    }
                }
            }
        }
        Ok(())
    }
    unsafe fn menu(&mut self) -> Result<()> {
        let menu = CreatePopupMenu()?;
        let checked = |b| if b { MF_CHECKED } else { MF_STRING };
        AppendMenuW(menu, MF_STRING, 1, w!("浮窗设置…"))?;
        AppendMenuW(menu, checked(self.cfg.topmost), 6, w!("始终置顶"))?;
        AppendMenuW(menu, checked(self.cfg.locked), 2, w!("锁定位置和缩放"))?;
        AppendMenuW(menu, checked(self.cfg.hide), 3, w!("全屏时隐藏"))?;
        AppendMenuW(menu, MF_STRING, 4, w!("回到 Dock 预设位置"))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
        AppendMenuW(menu, MF_STRING, 5, w!("退出 GlassPulse"))?;
        let p = cursor();
        let _ = SetForegroundWindow(self.hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            None,
            self.hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        match id {
            1 => enqueue(Event::Settings),
            2 => self.cfg.locked = !self.cfg.locked,
            3 => self.cfg.hide = !self.cfg.hide,
            4 => {
                self.cfg.pos = None;
                self.layout()?
            }
            5 => enqueue(Event::Quit),
            6 => self.cfg.topmost = !self.cfg.topmost,
            _ => {}
        }
        if id == 6 || !self.cfg.topmost {
            self.set_layer()?;
        }
        if matches!(id, 2..=4 | 6) {
            self.sync();
            self.save_later()
        }
        Ok(())
    }
    unsafe fn handle(&mut self, e: Event) -> Result<bool> {
        match e {
            Event::Quit => return Ok(false),
            Event::Tick => self.tick()?,
            Event::LayerChange => {
                dock::acknowledge();
                self.maintain_layer();
            }
            Event::Menu => self.menu()?,
            Event::Display => self.layout()?,
            Event::TrayRestore => tray(self.hwnd, NIM_ADD),
            Event::StartDrag if !self.cfg.locked => {
                let p = cursor();
                let r = rect(self.hwnd);
                self.drag = Some((p.x - r.left, p.y - r.top));
                let _ = SetCapture(self.hwnd);
            }
            Event::Move => {
                if let Some((dx, dy)) = self.drag {
                    let p = cursor();
                    self.cfg.pos = Some((p.x - dx, p.y - dy));
                    self.place();
                }
            }
            Event::StopDrag => {
                if self.drag.take().is_some() {
                    let _ = ReleaseCapture();
                    self.save_later()
                }
            }
            Event::Wheel(delta) if !self.cfg.locked => {
                self.wheel += delta;
                let steps = self.wheel / 120;
                self.wheel %= 120;
                if steps != 0 {
                    let r = rect(self.hwnd);
                    self.cfg.scale = (self.cfg.scale + steps * 5).clamp(50, 220);
                    let plan = self.painter.plan(&self.cfg, self.dpi)?;
                    let new_top = r.top + (self.plan.h - plan.h) / 2;
                    self.cfg.pos = Some((
                        r.left + (self.plan.w - plan.w) / 2,
                        new_top.max(monitor(self.hwnd).rcMonitor.top),
                    ));
                    self.layout()?;
                    self.sync();
                    self.save_later();
                }
            }
            Event::Settings => {
                if let Some(p) = &self.panel {
                    let _ = ShowWindow(p.hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(p.hwnd);
                } else {
                    match Panel::open(
                        self.hwnd,
                        &self.cfg,
                        self.painter.fonts().unwrap_or_default(),
                    ) {
                        Ok(panel) => self.panel = Some(panel),
                        Err(e) => error(&format!("无法打开设置，请检查 WebView2 运行时。\n{e}")),
                    }
                }
            }
            Event::PanelResize => {
                if let Some(p) = &self.panel {
                    p.resize()
                }
            }
            Event::ClosePanel => {
                self.save();
                self.close_panel()
            }
            Event::Ipc(s) => self.ipc(s)?,
            Event::Temp(v) => {
                self.elevated = (80..=225)
                    .contains(&v)
                    .then(|| (Instant::now(), v as f64 - 100.));
                self.sensor_msg = if self.elevated.is_some() {
                    ""
                } else {
                    "读取失败，请检查 PawnIO 驱动及 Intel 封装温度支持"
                }
                .into();
                self.status();
            }
            _ => {}
        }
        Ok(true)
    }
    unsafe fn close_panel(&mut self) {
        if let Some(p) = self.panel.take() {
            let h = p.hwnd;
            drop(p);
            let _ = DestroyWindow(h);
        }
    }
}
unsafe fn run() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1).is_some_and(|s| s == "--sensor") {
        if args.len() == 4
            && let (Ok(h), Ok(pid)) = (args[2].parse::<isize>(), args[3].parse())
        {
            sensors::sensor_main(HWND(h as _), pid)
        }
        return Ok(());
    }
    let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    if scheduler::setup_command(&args) {
        CoUninitialize();
        return Ok(());
    }
    debug_assert_eq!(CLASS.to_string().unwrap(), temperature::CLASS_NAME);
    if let Ok(old) = FindWindowW(CLASS, None) {
        if !args.iter().any(|s| s == "--silent") {
            let _ = PostMessageW(Some(old), OPEN, WPARAM(0), LPARAM(0));
        }
        return Ok(());
    }
    for (name, callback) in [
        (CLASS, proc as WindowProc),
        (PANEL, panel_proc as WindowProc),
    ] {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            hInstance: instance(),
            hIcon: icon(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: name,
            lpfnWndProc: Some(callback),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
        CLASS,
        w!("GlassPulse"),
        WS_POPUP,
        0,
        0,
        400,
        64,
        None,
        None,
        Some(instance()),
        None,
    )?;
    let painter = Painter::new(hwnd)?;
    let cfg = Config::load();
    let plan = painter.plan(&cfg, 1.)?;
    let (tx, rx) = mpsc::channel();
    sensors::spawn(tx);
    let mut app = App {
        hwnd,
        dock: dock::Watch::default(),
        cfg,
        painter,
        plan,
        dpi: 1.,
        panel: None,
        rx,
        sample: Sample::default(),
        elevated: None,
        sensor_msg: String::new(),
        reader_installed: scheduler::installed(),
        setup: None,
        reader_retry: Instant::now(),
        hidden: false,
        drag: None,
        running: false,
        store_at: None,
        wheel: 0,
    };
    app.layout()?;
    app.hidden = app.cfg.hide && fullscreen(hwnd);
    if !app.hidden {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        rf_glass::shown(hwnd.0 as isize);
    }
    app.set_layer()?;
    tray(hwnd, NIM_ADD);
    SetTimer(Some(hwnd), TIMER, 200, None);
    if args.iter().any(|s| s == "--settings") {
        enqueue(Event::Settings)
    }
    if app.reader_installed {
        app.start_reader();
    } else if args.iter().any(|s| s == "--enable-reader") {
        enqueue(Event::Ipc("enableReader".into()))
    } else if args.iter().any(|s| s == "--authorize") {
        enqueue(Event::Ipc("sensor".to_owned()))
    }
    let mut msg = MSG::default();
    'main: while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
        while let Some(event) = QUEUE.with_borrow_mut(|q| q.pop_front()) {
            if !app.handle(event)? {
                break 'main;
            }
        }
    }
    app.save();
    app.close_panel();
    tray(hwnd, NIM_DELETE);
    rf_glass::detach(hwnd.0 as isize);
    drop(app);
    let _ = DestroyWindow(hwnd);
    CoUninitialize();
    Ok(())
}
type WindowProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
unsafe fn error(s: &str) {
    MessageBoxW(
        None,
        &HSTRING::from(s),
        w!("GlassPulse"),
        MB_ICONERROR | MB_OK,
    );
}
fn main() {
    unsafe {
        if let Err(e) = run() {
            error(&format!("启动或绘制浮窗失败\n{e}"))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_layer_survives_resize() {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance()),
                None,
            )
            .unwrap();
            for pinned in [false, true, false] {
                window_layer(h, pinned).unwrap();
                SetWindowPos(h, None, 2, 3, 15, 17, SWP_NOACTIVATE | SWP_NOZORDER).unwrap();
                assert_eq!(
                    GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0,
                    pinned
                );
            }
            DestroyWindow(h).unwrap();
        }
    }
    #[test]
    fn fullscreen_bounds() {
        let m = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        assert!(covers(m, m));
        assert!(!covers(RECT { top: 32, ..m }, m));
        assert!(!covers(
            RECT {
                left: 0,
                right: 1920,
                ..m
            },
            m
        ));
    }
}
