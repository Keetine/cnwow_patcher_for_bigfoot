//! The trusted executable, its arguments and all UI text belong to this patch.
use crate::process::ExtensionProcess;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

mod selected {
    // Upstream CN-WoW Patcher CLI v1.41.0 (headless); it takes no arguments.
    pub const FILE: &str = "cnwow.exe";
    pub const ARGS: &[&str] = &[];
    pub const HASH: &str = "61cf16a1fa4de92d78a328854d520b9425f65c6613b43c2c3adc5646a129ed71";
    pub fn options() -> serde_json::Value {
        serde_json::json!({
            "id":"cnwow", "name":"反和谐", "icon":"☠",
            "description":"确认开启反和谐吗？(by adavak/CNWoW_Patcher)",
            "launcher":"bigfoot-patch.exe"
        })
    }
}

pub use selected::options;
use selected::{ARGS, FILE, HASH};

pub fn verify(root: &Path) -> Result<File, String> {
    // Keep the verified file read-locked until CreateProcessW returns.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(FILE))
        .map_err(|e| format!("无法打开补丁自带的 {FILE}：{e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!("{FILE} 必须是普通文件"));
    }
    let mut sha = Sha256::new();
    io::copy(&mut file, &mut sha).map_err(|e| e.to_string())?;
    let expected = option_env!("BIGFOOT_PATCH_TOOL_SHA256").unwrap_or(HASH);
    if !format!("{:x}", sha.finalize()).eq_ignore_ascii_case(expected) {
        return Err(format!("{FILE} 校验失败，请使用与补丁配套的原始文件"));
    }
    Ok(file)
}

#[derive(Default)]
pub struct Tool {
    process: Option<ExtensionProcess>,
    last_error: Option<String>,
}

impl Tool {
    fn dispatch(&mut self, root: &Path, action: &str) -> Result<(), String> {
        if action == "/stop" {
            self.process = None;
            self.last_error = None;
            return Ok(());
        }
        if let Some(child) = &self.process {
            if let Some(code) = child.exit_code()? {
                self.process = None;
                self.last_error = (code != 0).then(|| format!("{FILE} 已退出，退出码 {code}"));
            }
        }
        match action {
            "/start" if self.process.is_none() => {
                let _verified = verify(root)?;
                let args = ARGS.iter().map(|s| s.to_string()).collect::<Vec<_>>();
                self.process = Some(ExtensionProcess::start(&root.join(FILE), &args)?);
                self.last_error = None;
            }
            "/start" | "/status" => {}
            _ => return Err("不支持的操作".into()),
        }
        Ok(())
    }

    pub fn handle(&mut self, root: &Path, action: &str) -> Value {
        if let Err(error) = self.dispatch(root, action) {
            self.last_error = Some(error);
        }
        json!({"running": self.process.is_some(), "error": self.last_error})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_replaced_tool_is_never_executed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut tool = Tool::default();
        assert_eq!(
            tool.handle(root, "/status"),
            json!({"running":false,"error":null})
        );
        assert!(tool.handle(root, "/start")["error"].is_string());
        std::fs::write(root.join(FILE), b"changed").unwrap();
        let reply = tool.handle(root, "/start");
        assert!(reply["error"].as_str().unwrap().contains("校验失败"));
        assert_eq!(reply["running"], false);
        assert_eq!(tool.handle(root, "/status"), reply);
        assert_eq!(
            tool.handle(root, "/stop"),
            json!({"running":false,"error":null})
        );
    }
}
