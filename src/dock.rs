//! A Dock backdrop is a separate topmost window. Its place in the topmost
//! band can change without a single WM_WINDOWPOSCHANGED on our own window.
use super::*;
use std::cell::Cell;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

const BACKDROPS: [PCWSTR; 2] = [
    w!("rustyfiles.DockBackdropGlass"),
    w!("rustyfiles.DockBackdropLayered"),
];
pub const CHECK: u32 = WM_APP + 11;

// The Dock process also hosts a screen-sized Zed popup. A file manager or
// editor using the same window class must still count as real full screen.
pub unsafe fn is_dock_host(h: HWND) -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == 0 {
        return false;
    }
    for class in [BACKDROPS[0], BACKDROPS[1], w!("rustyfiles.DockCorner")] {
        if let Ok(peer) = FindWindowW(class, None) {
            let mut other = 0;
            GetWindowThreadProcessId(peer, Some(&mut other));
            if pid == other {
                return true;
            }
        }
    }
    false
}

thread_local! {
    static TARGET:Cell<Option<HWND>>=const{Cell::new(None)};
    static PENDING:Cell<bool>=const{Cell::new(false)};
}
pub fn acknowledge() {
    PENDING.set(false);
}

// Out-of-context callbacks are delivered on the installing UI thread. Queue
// one check per burst, never change z-order inside a WinEvent callback.
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if child != 0 {
        return;
    }
    // A top-level restack is reported on the desktop's *client*, not on
    // the window that was moved. Ignore child-control reorders elsewhere.
    match event {
        EVENT_OBJECT_REORDER if object == OBJID_CLIENT.0 && h == GetDesktopWindow() => {}
        EVENT_OBJECT_REORDER if object == OBJID_WINDOW.0 => {}
        EVENT_OBJECT_SHOW if object == OBJID_WINDOW.0 && is_backdrop(h) => {}
        _ => return,
    }
    if let Some(target) = TARGET.get()
        && !PENDING.replace(true)
        && PostMessageW(Some(target), CHECK, WPARAM(0), LPARAM(0)).is_err()
    {
        acknowledge()
    }
}
unsafe fn is_backdrop(h: HWND) -> bool {
    let mut name = [0u16; 48];
    let n = GetClassNameW(h, &mut name) as usize;
    BACKDROPS.iter().any(|class| class.as_wide() == &name[..n])
}
fn overlaps(a: RECT, b: RECT) -> bool {
    a.left.max(b.left) < a.right.min(b.right) && a.top.max(b.top) < a.bottom.min(b.bottom)
}
unsafe fn pinned(h: HWND) -> bool {
    GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
}
unsafe fn cloaked(h: HWND) -> bool {
    let mut flags = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut flags as *mut u32).cast(), 4);
    flags != 0
}
// Walk only the windows *above* us. Bound the walk in case the shell is
// rearranging windows concurrently. Never reorder the Dock itself.
unsafe fn covering_backdrop(widget: HWND) -> Option<HWND> {
    let area = rect(widget);
    let mut current = widget;
    let mut highest = None;
    for _ in 0..256 {
        let Ok(prev) = GetWindow(current, GW_HWNDPREV) else {
            break;
        };
        if prev == widget || prev == current {
            break;
        }
        current = prev;
        if IsWindowVisible(prev).as_bool()
            && pinned(prev)
            && is_backdrop(prev)
            && overlaps(area, rect(prev))
            && !cloaked(prev)
        {
            highest = Some(prev);
        }
    }
    highest
}

#[derive(Default)]
pub struct Watch {
    hook: Option<HWINEVENTHOOK>,
    last: Option<Instant>,
    burst: u8,
}
impl Watch {
    pub unsafe fn enable(&mut self, widget: HWND, on: bool) {
        if !on {
            self.stop();
            return;
        }
        if self.hook.is_some() {
            return;
        }
        TARGET.set(Some(widget));
        let hook = SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_REORDER,
            None,
            Some(changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if !hook.is_invalid() {
            self.hook = Some(hook)
        }
    }
    unsafe fn stop(&mut self) {
        TARGET.set(None);
        acknowledge();
        if let Some(hook) = self.hook.take() {
            let _ = UnhookWinEvent(hook);
        }
        self.last = None;
        self.burst = 0;
    }
    pub unsafe fn repair(&mut self, widget: HWND) {
        if !IsWindowVisible(widget).as_bool() || IsIconic(widget).as_bool() {
            return;
        }
        // A recreated strip can be raised twice, by both ShowWindow and its
        // final placement. Handle both immediately, but bound a restack loop.
        if self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(80))
        {
            self.burst = 0;
        } else if self.burst >= 3 {
            return;
        }
        let after = if !pinned(widget) {
            HWND_TOPMOST
        } else if let Some(bar) = covering_backdrop(widget) {
            // Insert just in front of the strip. Menus, notifications and other
            // topmost windows already above the strip keep their places.
            match GetWindow(bar, GW_HWNDPREV) {
                Ok(w) if w == widget => return,
                Ok(w) if pinned(w) => w,
                _ => HWND_TOPMOST,
            }
        } else {
            return;
        };
        if cloaked(widget) {
            return;
        }
        if self.burst == 0 {
            self.last = Some(Instant::now());
        }
        self.burst += 1;
        let flags =
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING;
        if SetWindowPos(widget, Some(after), 0, 0, 0, 0, flags).is_ok() {
            rf_glass::shown(widget.0 as isize);
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { self.stop() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test windows have no redirection surface or content. They exercise real
    // HWND ordering without drawing over the desktop or activating a window.
    struct Popup(HWND);
    unsafe extern "system" fn popup_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, msg, w, l)
    }
    impl Popup {
        unsafe fn new(class: PCWSTR, area: RECT) -> Self {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(popup_proc),
                hInstance: instance(),
                lpszClassName: class,
                ..Default::default()
            };
            if class != w!("STATIC") {
                RegisterClassW(&wc);
            }
            Self(
                CreateWindowExW(
                    WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_NOREDIRECTIONBITMAP
                        | WS_EX_TOPMOST
                        | WS_EX_TRANSPARENT,
                    class,
                    None,
                    WS_POPUP | WS_VISIBLE,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    None,
                    None,
                    Some(instance()),
                    None,
                )
                .unwrap(),
            )
        }
        unsafe fn raise(&self) {
            SetWindowPos(
                self.0,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .unwrap();
        }
    }
    impl Drop for Popup {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    unsafe fn above(a: HWND, b: HWND) -> bool {
        let mut h = b;
        for _ in 0..256 {
            let Ok(prev) = GetWindow(h, GW_HWNDPREV) else {
                return false;
            };
            if prev == a {
                return true;
            }
            h = prev;
        }
        false
    }
    #[test]
    fn restores_only_where_covered() {
        unsafe {
            let area = RECT {
                left: 440,
                top: 384,
                right: 470,
                bottom: 401,
            };
            let widget = Popup::new(w!("STATIC"), area);
            let mut watch = Watch::default();
            let other = Popup::new(
                BACKDROPS[1],
                RECT {
                    left: 470,
                    right: 500,
                    ..area
                },
            );
            let menu = Popup::new(w!("STATIC"), area);
            watch.repair(widget.0);
            assert!(watch.last.is_none() && above(other.0, widget.0) && above(menu.0, widget.0));
            for class in BACKDROPS {
                let bar = Popup::new(class, area);
                for _ in 0..5 {
                    watch.last = None;
                    bar.raise();
                    menu.raise();
                    assert!(above(bar.0, widget.0));
                    let foreground = GetForegroundWindow();
                    watch.repair(widget.0);
                    assert!(above(widget.0, bar.0));
                    assert!(above(menu.0, widget.0));
                    assert_eq!(GetForegroundWindow(), foreground);
                    assert_eq!(rect(widget.0), area);
                    assert!(pinned(widget.0));
                    watch.last = None;
                    watch.repair(widget.0);
                    assert!(watch.last.is_none());
                }
            }
            let bar = Popup::new(BACKDROPS[0], area);
            let _ = ShowWindow(widget.0, SW_HIDE);
            watch.repair(widget.0);
            assert!(watch.last.is_none() && !IsWindowVisible(widget.0).as_bool());
            drop(bar);
        }
    }

    #[test]
    #[ignore = "requires a running, visible, pinned GlassPulse instance"]
    fn live_dock_reorder() {
        unsafe {
            let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let widget = FindWindowW(CLASS, None).unwrap();
            assert!(pinned(widget) && IsWindowVisible(widget).as_bool());
            let area = rect(widget);
            let mut times = Vec::new();
            for _ in 0..3 {
                for class in BACKDROPS {
                    let bar = Popup::new(class, area);
                    for _ in 0..3 {
                        let start = Instant::now();
                        bar.raise();
                        while !above(widget, bar.0) && start.elapsed() < Duration::from_secs(2) {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        assert!(
                            above(widget, bar.0),
                            "widget stayed behind the simulated backdrop"
                        );
                        assert_eq!(rect(widget), area);
                        times.push(start.elapsed().as_millis());
                        std::thread::sleep(Duration::from_millis(90));
                    }
                }
            }
            println!("recovery times in ms: {times:?}");
        }
    }
}
