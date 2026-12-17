//! Per-user protocol for explicit activation. The URL is never interpolated
//! into a command, and the handler can only connect to an existing client.
use sha2::{Digest, Sha256};
use std::{io, path::Path};
use winreg::{
    enums::{HKEY_CURRENT_USER, REG_OPENED_EXISTING_KEY},
    RegKey,
};

const DESCRIPTION: &str = "URL:Bigfoot local tool";
const COMMAND: &str = r"shell\open\command";

pub struct Protocol {
    scheme: String,
    command: String,
}

impl Protocol {
    pub fn new(root: &Path) -> Result<Self, String> {
        // Use the same key after an application update replaces web/index.html.
        let exe = root
            .join("bigfoot-patch.exe")
            .canonicalize()
            .map_err(|e| format!("无法定位 bigfoot-patch.exe：{e}"))?;
        let path = exe.to_str().ok_or("补丁路径不是有效的 Unicode 文本")?;
        Self::for_path(path.strip_prefix(r"\\?\").unwrap_or(path))
    }

    fn for_path(path: &str) -> Result<Self, String> {
        // Percent sequences in Shell associations can be expanded as parameters.
        if !Path::new(path).is_absolute() || path.contains(['"', '%', '\0']) {
            return Err("请将补丁放在不含 % 或引号的本地目录中".into());
        }
        let hash = format!("{:x}", Sha256::digest(path.to_lowercase().as_bytes()));
        Ok(Self {
            scheme: format!("bigfoot-patch-{}", &hash[..24]),
            command: format!(r#""{path}" connect"#),
        })
    }

    pub fn url(&self) -> String {
        format!("{}://connect", self.scheme)
    }

    fn key(&self) -> String {
        format!(r"Software\Classes\{}", self.scheme)
    }

    // Never overwrite or remove a key whose contents are not exclusively ours.
    fn check(&self, key: &RegKey) -> io::Result<()> {
        let shell = key.open_subkey("shell")?;
        let open = shell.open_subkey("open")?;
        let command = open.open_subkey("command")?;
        let exact = |k: &RegKey, values, sub_keys| -> io::Result<bool> {
            let info = k.query_info()?;
            Ok(info.values == values && info.sub_keys == sub_keys)
        };
        if !exact(key, 2, 1)?
            || !exact(&shell, 0, 1)?
            || !exact(&open, 0, 1)?
            || !exact(&command, 1, 0)?
            || key.get_value::<String, _>("")? != DESCRIPTION
            || !key.get_value::<String, _>("URL Protocol")?.is_empty()
            || command.get_value::<String, _>("")? != self.command
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "协议已被其他程序使用或更改",
            ));
        }
        Ok(())
    }

    /// Returns true only if this call created a new registration.
    pub fn register(&self) -> Result<bool, String> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let name = self.key();
        let (key, disposition) = user
            .create_subkey(&name)
            .map_err(|e| format!("无法为当前用户注册补丁链接：{e}"))?;
        if matches!(disposition, REG_OPENED_EXISTING_KEY) {
            self.check(&key)
                .map_err(|e| format!("未覆盖已有协议：{e}"))?;
            return Ok(false);
        }
        let write = || -> io::Result<()> {
            key.set_value("", &DESCRIPTION)?;
            key.create_subkey(COMMAND)?.0.set_value("", &self.command)?;
            key.set_value("URL Protocol", &"")?;
            self.check(&key)
        };
        if let Err(error) = write() {
            drop(key);
            let _ = user.delete_subkey_all(&name);
            return Err(format!("无法完成补丁链接注册：{error}"));
        }
        Ok(true)
    }

    pub fn unregister(&self) -> Result<(), String> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let name = self.key();
        match user.open_subkey(&name) {
            Ok(key) => self
                .check(&key)
                .map_err(|e| format!("未删除已变化的协议：{e}"))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("无法检查补丁链接：{e}")),
        }
        user.delete_subkey_all(&name)
            .map_err(|e| format!("无法移除补丁链接：{e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_is_specific_to_a_directory_and_takes_no_url_arguments() {
        let exe = r"C:\本地 示例\bigfoot-patch.exe";
        let protocol = Protocol::for_path(exe).unwrap();
        assert_eq!(protocol.command, format!("\"{exe}\" connect"));
        assert_eq!(
            protocol.url(),
            Protocol::for_path(&exe.to_uppercase()).unwrap().url()
        );
        assert_ne!(
            protocol.url(),
            Protocol::for_path(r"C:\other\bigfoot-patch.exe")
                .unwrap()
                .url()
        );
        assert!(Protocol::for_path(r"C:\%1\bigfoot-patch.exe").is_err());
        assert!(Protocol::for_path("relative.exe").is_err());
    }
}
