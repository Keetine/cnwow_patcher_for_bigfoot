//! Standalone Windows patch. Nothing in this crate is linked into Bigfoot.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod client;
mod html;
mod http;
mod process;
mod protocol;
mod tool;

use protocol::Protocol;
use sha2::{Digest, Sha256};
use std::{
    env, io,
    net::{Ipv4Addr, TcpListener},
    path::Path,
    process::{Command, ExitCode},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, HSTRING},
    Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
    },
};

// The first line is part of the inline JavaScript. No sidecar or client API.
const PREFIX: &str = "(() => { const [port, ticket] = ";

struct Endpoint {
    port: u16,
    ticket: String,
}

impl Endpoint {
    fn new() -> Result<Self, String> {
        let listener = listen(0)?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let mut random = [0_u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let ticket = random.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self { port, ticket })
    }

    fn script(&self, url: &str) -> String {
        let activation = serde_json::json!(url);
        let endpoint = serde_json::json!([self.port, self.ticket]);
        let transport = include_str!("transport.js");
        let ui = include_str!("ui.js");
        let options = tool::options();
        format!("{PREFIX}{endpoint};\nconst activation = {activation};\n{transport}\n{ui}({{...{options}, request}});\n}})();")
    }

    fn parse(script: &str, url: &str) -> Option<Self> {
        let line = script
            .lines()
            .next()?
            .strip_prefix(PREFIX)?
            .strip_suffix(';')?;
        let (port, ticket): (u16, String) = serde_json::from_str(line).ok()?;
        if port < 1024
            || ticket.len() != 64
            || !ticket
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        let endpoint = Self { port, ticket };
        (endpoint.script(url) == script).then_some(endpoint)
    }
}

fn listen(port: u16) -> Result<TcpListener, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| {
        format!("无法打开本机端口，请先退出已运行的补丁。若端口被占用，请卸载补丁再安装。\n{e}")
    })
}

// The previous two builds differ only in the ticket/port line per install.
// Only upgrade known scripts for this exact tool, never an arbitrary inline block.
fn previous_release(script: &str) -> bool {
    let known = [
        "85734f080fe38c32eefb4e4cae3f6cc2105ab3b3ce43877c0d14c8c09bf16c4a",
        "55d375e5af4cadb62e0ebca20cfc0fc81f0a09ee2f621b5bf4a8dbe18f042b64",
        // Previous release shipping the old CNWoW CLI fork (watch arguments).
        "fc6e284be6287c8cba012ed5e09579ed9667a4e2bf20a283526d8344b55e4ffb",
    ];
    let Some((header, body)) = script.split_once('\n') else {
        return false;
    };
    header.starts_with(PREFIX)
        && known.contains(
            &format!(
                "{:x}",
                Sha256::digest(body.replace("\r\n", "\n").as_bytes())
            )
            .as_str(),
        )
}

fn install(root: &Path) -> Result<(), String> {
    let current = html::installed_script(root)?;
    tool::verify(root)?;
    let protocol = Protocol::new(root)?;
    let url = protocol.url();
    let endpoint = match current.as_deref() {
        None => Endpoint::new()?,
        Some(script) if previous_release(script) => Endpoint::new()?,
        Some(script) => Endpoint::parse(script, &url)
            .ok_or("已有其他补丁或安装路径已变化。请先运行 Remove-Patch.cmd，再安装新补丁。")?,
    };
    let registered = protocol.register()?;
    if let Err(error) = html::install(root, &endpoint.script(&url)) {
        if registered {
            protocol.unregister().map_err(|e| format!("{error}\n{e}"))?;
        }
        return Err(error);
    }
    Ok(())
}

fn remove(root: &Path) -> Result<(), String> {
    let protocol = Protocol::new(root)?;
    html::remove(root)?;
    protocol.unregister()
}

fn run(root: &Path, connect_only: bool) -> Result<(), String> {
    let url = Protocol::new(root)?.url();
    let endpoint = html::installed_script(root)?
        .as_deref()
        .and_then(|script| Endpoint::parse(script, &url))
        .ok_or("请先运行 Install-Patch.cmd 安装或更新补丁。")?;
    let exe = root.join("bigfoot-rebuild.exe");
    let existing = client::find(&exe)?;
    if connect_only && existing.is_none() {
        return Ok(());
    }
    tool::verify(root)?;
    let listener = listen(endpoint.port)?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut tool = tool::Tool::default();
    let started = Instant::now();
    let mut child = if existing.is_none() {
        Some(
            Command::new(&exe)
                .current_dir(root)
                .spawn()
                .map_err(|e| format!("启动大脚失败：{e}"))?,
        )
    } else {
        None
    };
    let mut authenticated = false;
    loop {
        if let Some(existing) = &existing {
            if existing.exited()? {
                return Ok(());
            }
        } else if let Some(child) = &mut child {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                if !status.success() || started.elapsed() < Duration::from_secs(2) {
                    return Err(format!(
                        "大脚已退出（{status}）。请确认没有运行其他目录中的大脚。"
                    ));
                }
                return Ok(());
            }
        }
        // A protocol invocation alone may never launch a tool. Close an
        // unclaimed connection if the page is gone or its request was denied.
        if connect_only && !authenticated && started.elapsed() > Duration::from_secs(15) {
            return Ok(());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = http::serve(stream, &endpoint.ticket, |path| {
                    authenticated = true;
                    tool.handle(root, path)
                });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(80))
            }
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(format!("本地连接异常：{e}")),
        }
    }
}

fn notify(message: &str, error: bool) {
    let icon = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("大脚补丁"),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}

fn execute() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("找不到补丁目录")?;
    let mut args = env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (Some("install"), None) => {
            install(root)?;
            notify("补丁已安装完成。", false);
        }
        (Some("remove"), None) => {
            remove(root)?;
            notify("补丁已卸载完成。", false);
        }
        // Windows protocol activation. Errors are handled in the requesting page.
        (Some("connect"), None) => {
            let _ = run(root, true);
        }
        // Double-click the EXE to launch Bigfoot with the patch attached.
        (None, None) => run(root, false)?,
        _ => return Err("用法：bigfoot-patch.exe install | remove".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            notify(&error, true);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_complete_script_and_this_install_location_are_recognized() {
        let url = "bigfoot-patch-0123456789abcdef01234567://connect";
        let endpoint = Endpoint::new().unwrap();
        let script = endpoint.script(url);
        assert_eq!(Endpoint::parse(&script, url).unwrap().port, endpoint.port);
        assert!(Endpoint::parse(&script, "other://connect").is_none());
        assert!(Endpoint::parse(&script.replace(&endpoint.ticket, "bad"), url).is_none());
        assert!(Endpoint::parse(&script.replace("window.fetch", "other"), url).is_none());
        assert!(Endpoint::parse(&script.replace(&endpoint.port.to_string(), "0"), url).is_none());
        assert!(!previous_release(&script));
        assert!(!previous_release(&format!("{PREFIX}[];\nexample")));
        assert!(!script.to_ascii_lowercase().contains("</script"));
        assert!(!script.contains("bigfoot-desktop-patch"));
    }
}
