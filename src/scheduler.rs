//! Install an on-demand reader with explicit Windows consent. The scheduled
//! action has no arguments, triggers, writable config or external scripts.
use std::{fs, io, mem::size_of, os::windows::fs::MetadataExt, path::PathBuf, time::Duration};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::{Com::*, TaskScheduler::*, Threading::*, Variant::VARIANT},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{BSTR, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};
const READER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/GlassPulseReader.exe"));
const INSTALL: &str = "--install-reader";
const REMOVE: &str = "--remove-reader";

struct Registration {
    sid: String,
    name: BSTR,
    dir: PathBuf,
}
unsafe fn current_sid() -> Result<String> {
    let mut token = HANDLE::default();
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
    let mut buf = [0usize; 64];
    let mut n = 0;
    let result = GetTokenInformation(
        token,
        TokenUser,
        Some(buf.as_mut_ptr().cast()),
        size_of_val(&buf) as u32,
        &mut n,
    );
    let _ = CloseHandle(token);
    result?;
    let user = &*buf.as_ptr().cast::<TOKEN_USER>();
    let mut s = PWSTR::null();
    ConvertSidToStringSidW(user.User.Sid, &mut s)?;
    let value = s.to_string();
    let _ = LocalFree(Some(HLOCAL(s.0.cast())));
    value.map_err(|_| Error::from(E_INVALIDARG))
}
unsafe fn root() -> Result<ITaskFolder> {
    let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
    let empty = VARIANT::default();
    svc.Connect(&empty, &empty, &empty, &empty)?;
    svc.GetFolder(&BSTR::from("\\"))
}
impl Registration {
    unsafe fn current() -> Result<Self> {
        let sid = current_sid()?;
        let name = BSTR::from(format!("GlassPulse.Temperature.{sid}"));
        let folder = SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, KF_FLAG_DEFAULT, None)?;
        let path = folder.to_string();
        CoTaskMemFree(Some(folder.0.cast()));
        let dir = PathBuf::from(path.map_err(|_| Error::from(E_INVALIDARG))?)
            .join(format!("GlassPulse.Temperature.{sid}"));
        Ok(Self { sid, name, dir })
    }
    fn exe(&self) -> PathBuf {
        self.dir.join("GlassPulseReader.exe")
    }
    fn xml(&self) -> String {
        let sid = &self.sid;
        let path = self
            .exe()
            .display()
            .to_string()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>GlassPulse · Intel CPU 封装温度。由浮窗按需启动，浮窗退出时停止。</Description></RegistrationInfo>
  <Principals><Principal id="Reader"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand><ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
  </Settings>
  <Actions Context="Reader"><Exec><Command>{path}</Command></Exec></Actions>
</Task>"#
        )
    }
    unsafe fn find(&self, folder: &ITaskFolder) -> Result<Option<IRegisteredTask>> {
        let t = match folder.GetTask(&self.name) {
            Ok(t) => t,
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => return Err(e),
        };
        let actions = t.Definition()?.Actions()?;
        let mut count = 0;
        actions.Count(&mut count)?;
        let action: IExecAction = actions.get_Item(1)?.cast()?;
        let (mut path, mut args) = (BSTR::new(), BSTR::new());
        action.Path(&mut path)?;
        action.Arguments(&mut args)?;
        if count != 1 || std::path::Path::new(&path.to_string()) != self.exe() || !args.is_empty() {
            return Err(E_ACCESSDENIED.into());
        }
        Ok(Some(t))
    }
    fn check_folder(&self) -> io::Result<()> {
        let m = fs::symlink_metadata(&self.dir)?;
        if !m.is_dir() || m.file_attributes() & 0x400 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
    unsafe fn install(&self) -> std::result::Result<(), Box<dyn std::error::Error>> {
        use io::Write;
        let folder = root()?;
        if self.find(&folder)?.is_some() {
            return Err("已经安装。请先撤销授权再重试。".into());
        }
        fs::create_dir(&self.dir)?;
        self.check_folder()?;
        let result = (|| -> std::result::Result<(), Box<dyn std::error::Error>> {
            let mut f = fs::File::create_new(self.exe())?;
            f.write_all(READER)?;
            f.sync_all()?;
            drop(f);
            // Only administrators and SYSTEM can change the registered action.
            let acl = format!(
                "O:BAG:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;GRGX;;;{})",
                self.sid
            );
            folder.RegisterTask(
                &self.name,
                &BSTR::from(self.xml()),
                TASK_CREATE.0 | TASK_DONT_ADD_PRINCIPAL_ACE.0,
                &VARIANT::from(BSTR::from(self.sid.as_str())),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::from(BSTR::from(acl)),
            )?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(self.exe());
            let _ = fs::remove_dir(&self.dir);
        }
        result
    }
    unsafe fn remove(&self) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let folder = root()?;
        if let Some(t) = self.find(&folder)? {
            if t.State()? == TASK_STATE_RUNNING {
                t.Stop(0)?;
            }
            folder.DeleteTask(&self.name, 0)?;
        }
        if self.dir.try_exists()? {
            self.check_folder()?;
            for i in 0..25 {
                match fs::remove_file(self.exe()) {
                    Ok(()) => break,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(_) if i < 24 => std::thread::sleep(Duration::from_millis(100)),
                    Err(e) => return Err(e.into()),
                }
            }
            fs::remove_dir(&self.dir)?;
        }
        Ok(())
    }
}
pub unsafe fn setup_command(args: &[String]) -> bool {
    if !matches!(args.get(1).map(String::as_str), Some(INSTALL | REMOVE)) {
        return false;
    }
    let apply = || -> std::result::Result<(), Box<dyn std::error::Error>> {
        let r = Registration::current()?;
        if args.get(2) != Some(&r.sid) {
            return Err("请使用当前登录的管理员账户完成授权。".into());
        }
        if args[1] == INSTALL {
            r.install()
        } else {
            r.remove()
        }
    };
    if let Err(e) = apply() {
        super::error(&format!("更改温度授权失败。\n{e}"));
        std::process::exit(1)
    }
    true
}

pub struct Setup(HANDLE);
impl Setup {
    pub unsafe fn request(hwnd: HWND, enable: bool) -> Result<Self> {
        let action = if enable { INSTALL } else { REMOVE };
        let args = HSTRING::from(format!("{action} {}", current_sid()?));
        let path = HSTRING::from(
            std::env::current_exe()
                .map_err(|_| Error::from(E_FAIL))?
                .as_os_str(),
        );
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            hwnd,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(path.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info)?;
        Ok(Self(info.hProcess))
    }
    pub unsafe fn finished(&self) -> Option<bool> {
        let mut code = 0;
        if GetExitCodeProcess(self.0, &mut code).is_err() {
            return Some(false);
        }
        (code != 259).then_some(code == 0)
    }
}
impl Drop for Setup {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub unsafe fn connect() -> Result<bool> {
    let r = Registration::current()?;
    let Some(task) = r.find(&root()?)? else {
        return Ok(false);
    };
    if !r.exe().is_file() {
        return Err(ERROR_FILE_NOT_FOUND.to_hresult().into());
    }
    task.Run(&VARIANT::default())?;
    Ok(true)
}
pub unsafe fn installed() -> bool {
    Registration::current()
        .is_ok_and(|r| r.dir.is_dir() || root().and_then(|f| r.find(&f)).ok().flatten().is_some())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_definition() {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let r = Registration::current().unwrap();
            let xml = r.xml();
            assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
            assert!(!xml.contains("<Triggers>") && !xml.contains("<Arguments>"));
            assert_eq!(&READER[..2], b"MZ");
            assert!(r.exe().is_absolute());
            assert!(r.find(&root().unwrap()).is_ok());
            CoUninitialize()
        }
    }
}
