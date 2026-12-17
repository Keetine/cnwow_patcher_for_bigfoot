//! Windows Job 只管理补丁启动器自己创建的工具进程和它的子进程。

use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, ResumeThread, TerminateProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, CREATE_SUSPENDED, PROCESS_INFORMATION, STARTUPINFOW,
};

const COMMAND_LINE_LIMIT: usize = 32_767; // CreateProcessW 的 UTF-16 上限，含末尾 NUL。

fn handle(value: &OwnedHandle) -> HANDLE {
    HANDLE(value.as_raw_handle())
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

fn command_line(exe: &Path, args: &[String]) -> Result<Vec<u16>, String> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    if !exe.is_absolute()
        || !exe
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("扩展程序必须使用 EXE 绝对路径".into());
    }

    let mut line = Vec::new();
    let mut push = |unit| -> Result<(), String> {
        if line.len() >= COMMAND_LINE_LIMIT {
            return Err("扩展程序命令行过长".into());
        }
        line.push(unit);
        Ok(())
    };
    push(QUOTE)?;
    for unit in exe.as_os_str().encode_wide() {
        if matches!(unit, 0 | QUOTE) {
            return Err("扩展程序路径包含非法字符".into());
        }
        push(unit)?;
    }
    push(QUOTE)?;
    for arg in args {
        push(b' ' as u16)?;
        push(QUOTE)?;
        // CRT 规则：引号前的连续反斜杠要加倍，参数内的字面引号还需额外转义。
        let mut slashes = 0;
        for unit in arg.encode_utf16() {
            if unit == 0 {
                return Err("扩展程序参数不能包含 NUL".into());
            }
            if unit == QUOTE {
                for _ in 0..=slashes {
                    push(SLASH)?;
                }
            }
            push(unit)?;
            slashes = if unit == SLASH { slashes + 1 } else { 0 };
        }
        for _ in 0..slashes {
            push(SLASH)?;
        }
        push(QUOTE)?;
    }
    push(0)?;
    Ok(line)
}

pub(super) struct ExtensionProcess {
    job: Option<OwnedHandle>,
    process: OwnedHandle,
}

impl ExtensionProcess {
    pub(super) fn start(exe: &Path, args: &[String]) -> Result<Self, String> {
        let mut line = command_line(exe, args)?;
        let dir = exe.parent().ok_or("扩展程序缺少工作目录")?;
        Self::launch(exe, dir, &mut line).map_err(|error| format!("无法启动扩展程序：{error}"))
    }

    fn launch(exe: &Path, dir: &Path, line: &mut [u16]) -> windows::core::Result<Self> {
        let application = wide(exe.as_os_str());
        let current_dir = wide(dir.as_os_str());
        let info = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut child = PROCESS_INFORMATION::default();
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // 所有缓冲区均以 NUL 结尾，句柄不可继承。先加入 Job 再恢复线程，避免子进程脱离管理。
        unsafe {
            let raw_job = CreateJobObjectW(None, PCWSTR::null())?;
            let job = OwnedHandle::from_raw_handle(raw_job.0);
            SetInformationJobObject(
                handle(&job),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            CreateProcessW(
                PCWSTR(application.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_SUSPENDED,
                None,
                PCWSTR(current_dir.as_ptr()),
                &info,
                &mut child,
            )?;
            let process = OwnedHandle::from_raw_handle(child.hProcess.0);
            let thread = OwnedHandle::from_raw_handle(child.hThread.0);
            if let Err(error) = AssignProcessToJobObject(handle(&job), handle(&process)) {
                let _ = TerminateProcess(handle(&process), 1);
                return Err(error);
            }
            if ResumeThread(handle(&thread)) == u32::MAX {
                return Err(windows::core::Error::from_thread());
            }
            Ok(Self {
                job: Some(job),
                process,
            })
        }
    }

    pub(super) fn exit_code(&self) -> Result<Option<u32>, String> {
        match unsafe { WaitForSingleObject(handle(&self.process), 0) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                unsafe { GetExitCodeProcess(handle(&self.process), &mut code) }
                    .map_err(|error| format!("读取扩展程序退出码失败：{error}"))?;
                Ok(Some(code))
            }
            _ => Err(format!(
                "无法检查扩展进程：{}",
                windows::core::Error::from_thread()
            )),
        }
    }
}

impl Drop for ExtensionProcess {
    fn drop(&mut self) {
        drop(self.job.take());
        // 关闭最后一个 Job 句柄会终止整个进程树，限制等待时间以免拖住客户端退出。
        let _ = unsafe { WaitForSingleObject(handle(&self.process), 1500) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::UI::Shell::CommandLineToArgvW;

    #[test]
    fn arguments_round_trip_through_windows_parser() {
        let exe = r"C:\有 空格\工具.exe";
        let args = [
            "",
            "中 文🎵",
            "x\ty",
            r#"a"b"#,
            r#"a\\"b"#,
            r"C:\末尾\",
            "& | %TEMP%",
        ];
        let line = command_line(Path::new(exe), &args.map(String::from)).unwrap();
        assert_eq!(line.last(), Some(&0));
        let mut count = 0;
        // CommandLineToArgvW 将指针数组和字符串分配在同一块内存中。
        let decoded: Vec<String> = unsafe {
            let values = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
            assert!(!values.is_null());
            let strings = std::slice::from_raw_parts(values, count as usize)
                .iter()
                .map(|item| item.to_string().unwrap())
                .collect();
            let _ = LocalFree(Some(HLOCAL(values.cast())));
            strings
        };
        assert_eq!(decoded[0], exe);
        assert_eq!(decoded[1..], args);
    }

    #[test]
    fn rejects_invalid_paths_nulls_and_oversize_encoded_command_lines() {
        let exe = Path::new(r"C:\test.exe");
        assert!(command_line(Path::new("test.exe"), &[]).is_err());
        assert!(command_line(Path::new(r"C:\test.cmd"), &[]).is_err());
        assert!(command_line(Path::new("C:\\te\0st.exe"), &[]).is_err());
        assert!(command_line(exe, &["bad\0arg".into()]).is_err());
        let overhead = command_line(exe, &[String::new()]).unwrap().len();
        assert_eq!(
            command_line(exe, &["x".repeat(COMMAND_LINE_LIMIT - overhead)])
                .unwrap()
                .len(),
            COMMAND_LINE_LIMIT
        );
        assert!(command_line(exe, &["\\".repeat(COMMAND_LINE_LIMIT / 2)]).is_err());
    }

    #[test]
    fn closing_job_stops_only_its_own_benign_child() {
        let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let args = [
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 60",
        ];
        let child = ExtensionProcess::start(&exe, &args.map(String::from)).unwrap();
        let process = child.process.try_clone().unwrap();
        assert_eq!(child.exit_code().unwrap(), None);
        drop(child);
        assert_eq!(
            unsafe { WaitForSingleObject(handle(&process), 5000) },
            WAIT_OBJECT_0
        );
    }

    #[test]
    fn reports_natural_exit() {
        let exe = std::env::current_exe().unwrap();
        let child = ExtensionProcess::start(&exe, &["--help".into()]).unwrap();
        assert_eq!(
            unsafe { WaitForSingleObject(handle(&child.process), 5000) },
            WAIT_OBJECT_0
        );
        assert_eq!(child.exit_code().unwrap(), Some(0));
    }
}
