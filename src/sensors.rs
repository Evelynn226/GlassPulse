use libloading::Library;
use std::{ffi::c_void, mem::size_of, time::Duration};
use windows::Win32::{
    Foundation::*,
    System::{SystemInformation::*, Threading::GetSystemTimes},
    UI::WindowsAndMessaging::*,
};

#[derive(Default, Clone, Copy, Debug)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub temp: Option<f64>,
    pub ram: Option<f64>,
    pub gpu: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub vram: Option<f64>,
}
impl Sample {
    pub fn values(&self) -> [String; 6] {
        let fmt = |v: Option<f64>, unit: &str, places: usize| {
            v.map(|v| format!("{v:.places$}{unit}"))
                .unwrap_or_else(|| "—".to_owned())
        };
        [
            fmt(self.cpu, "%", 1),
            fmt(self.temp, "°C", 1),
            fmt(self.ram, "GB", 1),
            fmt(self.gpu, "%", 1),
            fmt(self.gpu_temp, "°C", 1),
            fmt(self.vram, "GB", 2),
        ]
    }
}
fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = Default::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Some((ticks(kernel) + ticks(user), ticks(idle)))
}
fn utilization(old: (u64, u64), new: (u64, u64)) -> Option<f64> {
    let delta = new.0.checked_sub(old.0)?;
    let busy = delta.checked_sub(new.1.checked_sub(old.1)?)?;
    (delta > 0).then(|| busy as f64 * 100. / delta as f64)
}
const GB: f64 = 1073741824.;
pub fn spawn(tx: std::sync::mpsc::Sender<Sample>) {
    std::thread::spawn(move || {
        let mut last = cpu_times();
        let gpu = unsafe { Nvml::open() };
        let cpu = unsafe { Intel::open() };
        std::thread::sleep(Duration::from_millis(220));
        loop {
            let mut s = Sample::default();
            let now = cpu_times();
            s.cpu = last.zip(now).and_then(|(a, b)| utilization(a, b));
            last = now;
            let mut mem = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            unsafe {
                if GlobalMemoryStatusEx(&mut mem).is_ok() {
                    s.ram = Some((mem.ullTotalPhys - mem.ullAvailPhys) as f64 / GB);
                }
                if let Some(n) = &gpu {
                    n.read(&mut s);
                }
                s.temp = cpu.as_ref().and_then(|c| c.temperature());
            }
            if tx.send(s).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
type Ptr = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}
#[repr(C)]
#[derive(Default)]
struct Util {
    gpu: u32,
    memory: u32,
}
struct Nvml {
    lib: Library,
    device: Ptr,
}
impl Nvml {
    unsafe fn open() -> Option<Self> {
        let lib = Library::new(
            std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)?
                .join(r"System32\nvml.dll"),
        )
        .ok()?;
        let init = lib
            .get::<unsafe extern "C" fn() -> i32>(b"nvmlInit_v2\0")
            .ok()?;
        let by_index = lib
            .get::<unsafe extern "C" fn(u32, *mut Ptr) -> i32>(b"nvmlDeviceGetHandleByIndex_v2\0")
            .ok()?;
        let mut device = std::ptr::null_mut();
        if init() != 0 || by_index(0, &mut device) != 0 {
            return None;
        }
        Some(Self { lib, device })
    }
    unsafe fn read(&self, s: &mut Sample) {
        let mut util = Util::default();
        let mut mem = Memory::default();
        let mut t = 0;
        if let Ok(f) = self
            .lib
            .get::<unsafe extern "C" fn(Ptr, *mut Util) -> i32>(b"nvmlDeviceGetUtilizationRates\0")
            && f(self.device, &mut util) == 0
        {
            s.gpu = Some(util.gpu as f64)
        }
        if let Ok(f) = self
            .lib
            .get::<unsafe extern "C" fn(Ptr, u32, *mut u32) -> i32>(b"nvmlDeviceGetTemperature\0")
            && f(self.device, 0, &mut t) == 0
        {
            s.gpu_temp = Some(t as f64)
        }
        if let Ok(f) = self
            .lib
            .get::<unsafe extern "C" fn(Ptr, *mut Memory) -> i32>(b"nvmlDeviceGetMemoryInfo\0")
            && f(self.device, &mut mem) == 0
        {
            s.vram = Some(mem.used as f64 / GB)
        }
    }
}
impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            if let Ok(f) = self
                .lib
                .get::<unsafe extern "C" fn() -> i32>(b"nvmlShutdown\0")
            {
                f();
            }
        }
    }
}

use crate::temperature::Intel;
pub use crate::temperature::SENSOR;
// A separately authorized process has no web UI or command interface.
// Only temperature readings travel to the owning window.
pub unsafe fn sensor_main(hwnd: HWND, pid: u32) {
    let cpu = Intel::open();
    loop {
        let mut live_pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut live_pid));
        if live_pid == 0 || live_pid != pid {
            break;
        }
        let temp = cpu.as_ref().and_then(|c| c.temperature());
        if PostMessageW(
            Some(hwnd),
            SENSOR,
            WPARAM(temp.map_or(0, |t| (t + 100.) as usize)),
            LPARAM(0),
        )
        .is_err()
            || temp.is_none()
        {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::temperature::package_temp;
    #[test]
    fn deltas() {
        assert_eq!(utilization((10, 5), (110, 80)), Some(25.));
        assert_eq!(utilization((10, 5), (10, 5)), None)
    }
    #[test]
    fn digital_temp() {
        assert_eq!(package_temp(100 << 16, 1 << 31 | 61 << 16), Some(39.));
        assert_eq!(package_temp(100 << 16, 61 << 16), None)
    }
    #[test]
    fn columns() {
        let s = Sample {
            cpu: Some(13.5),
            temp: Some(33.7),
            ram: Some(23.),
            gpu: Some(35.),
            gpu_temp: Some(41.4),
            vram: Some(5.21),
        };
        assert_eq!(
            s.values(),
            ["13.5%", "33.7°C", "23.0GB", "35.0%", "41.4°C", "5.21GB"]
        );
    }
    #[test]
    fn live() {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn(tx);
        let s = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        println!("{s:?}");
        assert!(s.cpu.is_some() && s.ram.is_some())
    }
}
