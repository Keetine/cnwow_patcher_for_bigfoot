//! Observe the lifetime of the local client without taking ownership of it.
use std::{
    ffi::OsString,
    fs,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            },
        },
    },
};

pub struct RunningClient(OwnedHandle);

impl RunningClient {
    pub fn exited(&self) -> Result<bool, String> {
        match unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(format!(
                "无法确认大脚是否已退出：{}",
                windows::core::Error::from_thread()
            )),
        }
    }
}

fn session(pid: u32) -> windows::core::Result<u32> {
    let mut id = 0;
    unsafe { ProcessIdToSessionId(pid, &mut id)? };
    Ok(id)
}

// A candidate may exit or become inaccessible between the snapshot and the query.
// Retain only the exact match's handle, so PID reuse cannot extend the wait.
fn matching_client(pid: u32, current_session: u32, expected: &Path) -> Option<RunningClient> {
    if session(pid).ok()? != current_session {
        return None;
    }
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let handle = unsafe { OpenProcess(rights, false, pid).ok()? };
    let client = RunningClient(unsafe { OwnedHandle::from_raw_handle(handle.0) });
    if session(pid).ok()? != current_session {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    let actual = fs::canonicalize(OsString::from_wide(&path[..len as usize])).ok()?;
    (actual == expected && !client.exited().ok()?).then_some(client)
}

pub fn find(exe: &Path) -> Result<Option<RunningClient>, String> {
    let expected = fs::canonicalize(exe).map_err(|e| format!("无法定位大脚程序：{e}"))?;
    let name = expected.file_name().ok_or("大脚程序路径无效")?;
    let current_session = session(unsafe { GetCurrentProcessId() })
        .map_err(|e| format!("无法确认当前登录会话：{e}"))?;
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| format!("无法检查大脚运行状态：{e}"))?;
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(raw.0) };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut next = unsafe { Process32FirstW(raw, &mut entry) };
    loop {
        match next {
            Ok(()) => {
                let file = entry
                    .szExeFile
                    .split(|&unit| unit == 0)
                    .next()
                    .unwrap_or_default();
                if OsString::from_wide(file).eq_ignore_ascii_case(name) {
                    if let Some(client) =
                        matching_client(entry.th32ProcessID, current_session, &expected)
                    {
                        return Ok(Some(client));
                    }
                }
            }
            Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(None),
            Err(e) => return Err(format!("无法检查大脚运行状态：{e}")),
        }
        next = unsafe { Process32NextW(raw, &mut entry) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_only_this_tests_exact_path_and_session() {
        let own = std::env::current_exe().unwrap();
        let client = find(&own).unwrap().expect("current test process");
        assert!(!client.exited().unwrap());
        let pid = unsafe { GetCurrentProcessId() };
        let other_session = session(pid).unwrap().wrapping_add(1);
        assert!(matching_client(pid, other_session, &fs::canonicalize(&own).unwrap()).is_none());

        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join(own.file_name().unwrap());
        fs::write(&other, b"same name, different directory").unwrap();
        assert!(find(&other).unwrap().is_none());
    }
}
