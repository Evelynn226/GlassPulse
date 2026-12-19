#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod temperature;
use std::{thread::sleep, time::Duration};
#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn PostMessageW(hwnd: isize, msg: u32, w: usize, l: isize) -> i32;
}
fn main() {
    unsafe {
        let class: Vec<u16> = temperature::CLASS_NAME.encode_utf16().chain([0]).collect();
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut owner = 0;
        if hwnd == 0 || GetWindowThreadProcessId(hwnd, &mut owner) == 0 || owner == 0 {
            return;
        }
        let cpu = temperature::Intel::open();
        loop {
            let mut live = 0;
            GetWindowThreadProcessId(hwnd, &mut live);
            if live != owner {
                break;
            }
            let t = cpu.as_ref().and_then(|c| c.temperature());
            if PostMessageW(
                hwnd,
                temperature::SENSOR,
                t.map_or(0, |v| (v + 100.) as usize),
                1,
            ) == 0
                || t.is_none()
            {
                break;
            }
            sleep(Duration::from_secs(1));
        }
    }
}
