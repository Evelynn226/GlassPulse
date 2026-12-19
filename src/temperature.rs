//! Minimal Intel temperature reader shared by the widget and the standalone task.
//! The helper accepts no parameters, external modules or register selections.
use std::ffi::{c_char, c_void};
type Ptr = *mut c_void;
type Execute = unsafe extern "system" fn(
    Ptr,
    *const c_char,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type Close = unsafe extern "system" fn(Ptr) -> i32;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: Ptr, flags: u32) -> Ptr;
    fn GetProcAddress(lib: Ptr, name: *const c_char) -> Ptr;
    fn FreeLibrary(lib: Ptr) -> i32;
}
struct Dll(Ptr);
impl Drop for Dll {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
pub struct Intel {
    _lib: Dll,
    h: Ptr,
    execute: Execute,
    close: Close,
}
impl Intel {
    pub unsafe fn open() -> Option<Self> {
        let id = std::arch::x86_64::__cpuid(0);
        if id.ebx != u32::from_le_bytes(*b"Genu")
            || id.edx != u32::from_le_bytes(*b"ineI")
            || id.ecx != u32::from_le_bytes(*b"ntel")
            || id.eax < 6
            || std::arch::x86_64::__cpuid(6).eax & 64 == 0
        {
            return None;
        }
        let path: Vec<u16> = r"C:\Program Files\PawnIO\PawnIOLib.dll"
            .encode_utf16()
            .chain([0])
            .collect();
        // Resolve dependencies only from the installed DLL directory and System32.
        let lib = LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800);
        if lib.is_null() {
            return None;
        }
        let dll = Dll(lib);
        macro_rules! proc_addr {
            ($name:expr,$ty:ty) => {{
                let f = GetProcAddress(lib, $name.as_ptr());
                if f.is_null() {
                    return None;
                }
                std::mem::transmute::<Ptr, $ty>(f)
            }};
        }
        let open = proc_addr!(c"pawnio_open", unsafe extern "system" fn(*mut Ptr) -> i32);
        let load = proc_addr!(
            c"pawnio_load",
            unsafe extern "system" fn(Ptr, *const u8, usize) -> i32
        );
        let execute = proc_addr!(c"pawnio_execute", Execute);
        let close = proc_addr!(c"pawnio_close", Close);
        let mut h = std::ptr::null_mut();
        if open(&mut h) < 0 {
            return None;
        }
        let sensor = Self {
            _lib: dll,
            h,
            execute,
            close,
        };
        let module = include_bytes!("../vendor/pawnio/IntelMSR.bin");
        if load(h, module.as_ptr(), module.len()) < 0 {
            return None;
        }
        Some(sensor)
    }
    pub unsafe fn temperature(&self) -> Option<f64> {
        let read = |index: u64| {
            let (mut data, mut n) = (0, 0);
            ((self.execute)(
                self.h,
                c"ioctl_read_msr".as_ptr(),
                &index,
                1,
                &mut data,
                1,
                &mut n,
            ) >= 0
                && n == 1)
                .then_some(data)
        };
        package_temp(read(0x1a2)?, read(0x1b1)?)
    }
}
pub fn package_temp(target: u64, status: u64) -> Option<f64> {
    let tj = ((target >> 16) & 255) as i32;
    let t = tj - ((status >> 16) & 127) as i32;
    ((60..=125).contains(&tj) && (-20..=125).contains(&t) && status & (1 << 31) != 0)
        .then_some(t as f64)
}
impl Drop for Intel {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.h);
        }
    }
}
pub const SENSOR: u32 = 0x8000 + 9;
pub const CLASS_NAME: &str = "GlassPulse.Widget";
