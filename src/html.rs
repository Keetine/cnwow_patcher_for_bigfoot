//! Reversible edit of the Windows Bigfoot release entry only.
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const TAG: &str = "bigfoot-desktop-patch";
const BEGIN: &str = "<!-- bigfoot-desktop-patch:v1 ";
const OPEN: &str = " -->\n<script>\n";
const END: &str = "\n</script>\n<!-- /bigfoot-desktop-patch:v1 -->\n";
const CHANGED: &str = "入口、补丁或备份已变化，未覆盖现有文件";

fn hash(data: &str) -> String {
    format!("{:x}", Sha256::digest(data.as_bytes()))
}

fn backup(root: &Path, original: &str) -> PathBuf {
    root.join(format!(".{TAG}-{}.html.bak", hash(original)))
}

fn plain(path: &Path, directory: bool) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(format!("拒绝重解析点 {}", path.display()));
        }
    }
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(format!("路径类型不正确 {}", path.display()));
    }
    Ok(())
}

fn read(path: &Path) -> Result<String, String> {
    plain(path, false)?;
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn entry(root: &Path) -> Result<String, String> {
    // The caller always uses current_exe().parent(). No access to parent
    // directories above the patch installation is needed.
    plain(root, true)?;
    plain(&root.join("bigfoot-rebuild.exe"), false)?;
    plain(&root.join("web"), true)?;
    read(&root.join("web/index.html"))
}

fn check_layout(html: &str) -> Result<(), String> {
    let release = html.split("<script type=\"module\" ").skip(1).any(|tag| {
        let Some((src, _)) = tag
            .strip_prefix("crossorigin ")
            .unwrap_or(tag)
            .strip_prefix("src=\"/")
            .and_then(|s| s.split_once(".js\"></script>"))
        else {
            return false;
        };
        src.len() == 8
            && src
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    });
    if !release
        || !html.contains("<div id=\"root\"></div>")
        || html.matches("</body>").count() != 1
        || html.contains(TAG)
    {
        return Err("无法识别大脚 Windows 发行版主入口".into());
    }
    Ok(())
}

fn render(original: &str, script: &str) -> Result<String, String> {
    if script.trim().is_empty()
        || script.to_ascii_lowercase().contains("</script")
        || script.contains(BEGIN)
        || script.contains('\0')
    {
        return Err("补丁脚本为空或含保留标记".into());
    }
    let at = original.find("</body>").ok_or(CHANGED)?;
    let (before, after) = original.split_at(at);
    Ok(format!(
        "{before}{BEGIN}{} {}{OPEN}{script}{END}{after}",
        hash(original),
        hash(script)
    ))
}

struct Page {
    current: String,
    original: String,
    script: Option<String>,
}

fn load(root: &Path) -> Result<Page, String> {
    let current = entry(root)?;
    let (original, script) = if current.contains(TAG) {
        let (before, block) = current.split_once(BEGIN).ok_or(CHANGED)?;
        let (_, content) = block.split_once(OPEN).ok_or(CHANGED)?;
        let (script, after) = content.split_once(END).ok_or(CHANGED)?;
        let original = format!("{before}{after}");
        // Derive the path from the recovered bytes, never from marker text.
        if render(&original, script)? != current || read(&backup(root, &original))? != original {
            return Err(CHANGED.into());
        }
        (original, Some(script.to_owned()))
    } else {
        (current.clone(), None)
    };
    check_layout(&original)?;
    Ok(Page {
        current,
        original,
        script,
    })
}

fn write_new(path: &Path, data: &str) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    let result = file
        .write_all(data.as_bytes())
        .and_then(|_| file.sync_all());
    if result.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    result
}

fn replace(root: &Path, expected: &str, replacement: &str) -> Result<(), String> {
    // Keep temporary files outside the updater-managed web directory.
    let temp = root.join(format!(".{TAG}-{}.tmp", std::process::id()));
    write_new(&temp, replacement).map_err(|e| format!("无法暂存入口文件: {e}"))?;
    let commit = || {
        if entry(root)? != expected || read(&temp)? != replacement {
            return Err(CHANGED.into());
        }
        fs::rename(&temp, root.join("web/index.html")).map_err(|e| format!("无法替换入口文件: {e}"))
    };
    let result = commit();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub fn install(root: &Path, script: &str) -> Result<(), String> {
    let page = load(root)?;
    if page.script.as_deref() == Some(script) {
        return Ok(());
    }
    let html = render(&page.original, script)?;
    let path = backup(root, &page.original);
    if let Err(e) = write_new(&path, &page.original) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(format!("无法备份大脚入口: {e}"));
        }
    }
    if read(&path)? != page.original {
        return Err(CHANGED.into());
    }
    replace(root, &page.current, &html)
}

pub fn remove(root: &Path) -> Result<(), String> {
    let page = load(root)?;
    if page.script.is_some() {
        replace(root, &page.current, &page.original)?;
    }
    Ok(())
}

pub fn installed_script(root: &Path) -> Result<Option<String>, String> {
    Ok(load(root)?.script)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    const INDEX: &str = "\u{feff}<!doctype html>\r\n<head><title>大脚Wow</title>\r\n\
        <script type=\"module\" crossorigin src=\"/BecQCio-.js\"></script>\n\
        </head>\r\n<body>\r\n  <div id=\"root\"></div>\r\n  </body>\r\n</html>\n";
    const SCRIPT: &str = "\n  const label = '本地工具';\r\n";

    fn fixture() -> TempDir {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("bigfoot-rebuild.exe"), b"fixture").unwrap();
        fs::create_dir(dir.path().join("web")).unwrap();
        fs::write(dir.path().join("web/index.html"), INDEX).unwrap();
        dir
    }

    #[test]
    fn reinstall_and_replace_keep_one_block_and_restore_original_bytes() {
        let dir = fixture();
        let root = dir.path();
        assert_eq!(installed_script(root).unwrap(), None);
        install(root, SCRIPT).unwrap();
        let once = entry(root).unwrap();
        install(root, SCRIPT).unwrap();
        assert_eq!(entry(root).unwrap(), once);
        assert_eq!(installed_script(root).unwrap().as_deref(), Some(SCRIPT));
        assert_eq!(read(&backup(root, INDEX)).unwrap(), INDEX);
        install(root, "const next = 1;").unwrap();
        let twice = entry(root).unwrap();
        assert_eq!(twice.matches(BEGIN).count(), 1);
        assert!(!twice.contains(SCRIPT));
        assert!(twice.contains(&format!("{END}</body>")));
        assert_eq!(
            installed_script(root).unwrap().as_deref(),
            Some("const next = 1;")
        );
        remove(root).unwrap();
        remove(root).unwrap();
        assert_eq!(
            fs::read(root.join("web/index.html")).unwrap(),
            INDEX.as_bytes()
        );
        install(root, SCRIPT).unwrap();
        assert_eq!(entry(root).unwrap(), once);
    }

    #[test]
    fn declines_changed_html_script_markers_and_backup() {
        let dir = fixture();
        let root = dir.path();
        install(root, SCRIPT).unwrap();
        let saved = entry(root).unwrap();
        for changed in [
            saved.replace("BecQCio-", "DGFdMntS"),
            saved.replace(SCRIPT, "void 0;"),
            saved.replace(END, ""),
            saved.replace(BEGIN, "broken"),
        ] {
            fs::write(root.join("web/index.html"), &changed).unwrap();
            assert!(installed_script(root).is_err());
            assert!(install(root, SCRIPT).is_err());
            assert!(remove(root).is_err());
            assert_eq!(entry(root).unwrap(), changed);
        }
        fs::write(root.join("web/index.html"), &saved).unwrap();
        let path = backup(root, INDEX);
        fs::write(&path, "modified").unwrap();
        assert!(remove(root).is_err());
        assert!(install(root, SCRIPT).is_err());
        fs::remove_file(path).unwrap();
        assert!(remove(root).is_err());
        assert_eq!(entry(root).unwrap(), saved);
    }

    #[test]
    fn never_restore_an_old_release_over_a_new_one() {
        let dir = fixture();
        let root = dir.path();
        install(root, SCRIPT).unwrap();
        let newer = INDEX.replace("BecQCio-", "DGFdMntS");
        fs::write(root.join("web/index.html"), &newer).unwrap();
        remove(root).unwrap();
        assert_eq!(entry(root).unwrap(), newer);
        install(root, SCRIPT).unwrap();
        remove(root).unwrap();
        assert_eq!(entry(root).unwrap(), newer);
    }

    #[test]
    fn a_stale_writer_cannot_overwrite_a_changed_entry_or_existing_backup() {
        let dir = fixture();
        let root = dir.path();
        let path = backup(root, INDEX);
        fs::write(&path, "keep").unwrap();
        assert!(install(root, SCRIPT).is_err());
        assert_eq!(read(&path).unwrap(), "keep");
        assert!(replace(root, "outdated", SCRIPT).is_err());
        assert_eq!(entry(root).unwrap(), INDEX);
        assert_eq!(fs::read_dir(root.join("web")).unwrap().count(), 1);
    }

    #[test]
    fn refuses_other_layouts_and_unsafe_script_text() {
        let dir = fixture();
        let root = dir.path();
        for script in ["", "test</ScRiPt >", "bad\0text", BEGIN] {
            assert!(install(root, script).is_err());
            assert_eq!(entry(root).unwrap(), INDEX);
        }
        for html in [
            INDEX.replace("id=\"root\"", "id=\"test\""),
            INDEX.replace("BecQCio-.js", "src/main.tsx"),
            INDEX.replace("</body>", ""),
        ] {
            fs::write(root.join("web/index.html"), &html).unwrap();
            assert!(install(root, SCRIPT).is_err());
            assert_eq!(entry(root).unwrap(), html);
        }
        fs::write(root.join("web/index.html"), INDEX).unwrap();
        fs::remove_file(root.join("bigfoot-rebuild.exe")).unwrap();
        assert!(install(root, SCRIPT).is_err());
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn refuses_linked_entries() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_file as symlink;
        let dir = fixture();
        let root = dir.path();
        let file = root.join("web/index.html");
        let real = root.join("actual.html");
        fs::rename(&file, &real).unwrap();
        if let Err(e) = symlink(&real, &file) {
            #[cfg(windows)]
            if e.raw_os_error() == Some(1314) {
                return; // Creating symlinks can require privileges.
            }
            panic!("{e}");
        }
        assert!(install(root, SCRIPT).is_err());
        assert_eq!(read(&real).unwrap(), INDEX);
    }
}
