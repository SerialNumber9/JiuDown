use std::path::{Path, PathBuf};

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Locate the skill root. Prefer explicit env override, then the repo root
/// above target/release, then the current executable directory.
pub fn root() -> PathBuf {
    if let Ok(value) = std::env::var("JIUDOWN_SKILL_ROOT") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    let dir = exe_dir();
    if dir.ends_with("target/release") || dir.ends_with("target/debug") {
        if let Some(root) = dir.parent().and_then(Path::parent) {
            return root.to_path_buf();
        }
    }
    dir
}

pub fn data() -> PathBuf {
    root().join("data")
}
pub fn logs() -> PathBuf {
    root().join("logs")
}
pub fn bin() -> PathBuf {
    if crate::runtime::managed() {
        return exe_dir().join("bin");
    }
    root().join("bin")
}
pub fn components() -> PathBuf {
    root().join("components")
}
pub fn jobs() -> PathBuf {
    data().join("jobs")
}
pub fn plans() -> PathBuf {
    data().join("plans")
}

pub fn default_download_dir() -> PathBuf {
    if let Ok(value) = std::env::var("JIUDOWN_DOWNLOAD_DIR") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        };
        use windows::core::GUID;
        unsafe {
            if let Ok(path) =
                SHGetKnownFolderPath(&FOLDERID_Downloads as *const GUID, KF_FLAG_DEFAULT, None)
            {
                let length = (0..).find(|index| *path.0.add(*index) == 0).unwrap_or(0);
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(path.0, length));
                CoTaskMemFree(Some(path.0.cast()));
                if !text.is_empty() {
                    return PathBuf::from(text);
                }
            }
        }
    }
    root().join("Download")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_share_root() {
        assert!(data().starts_with(root()));
        assert!(logs().starts_with(root()));
        assert!(bin().starts_with(root()));
        assert!(jobs().starts_with(data()));
        assert!(plans().starts_with(data()));
    }
}
