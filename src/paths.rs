use std::path::{Path, PathBuf};

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
fn known_folder(id: windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    use windows::core::GUID;

    unsafe {
        let path = SHGetKnownFolderPath(&id as *const GUID, KF_FLAG_DEFAULT, None).ok()?;
        let length = (0..).find(|index| *path.0.add(*index) == 0)?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(path.0, length));
        CoTaskMemFree(Some(path.0.cast()));
        Some(PathBuf::from(text))
    }
}

pub fn app_root() -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
        if let Some(base) = known_folder(FOLDERID_LocalAppData) {
            return base.join("JiuDown");
        }
    }
    exe_dir()
}

fn portable_root() -> Option<PathBuf> {
    let dir = exe_dir();
    if dir.ends_with("data/app")
        && let Some(root) = dir.parent().and_then(Path::parent)
        && root.join("portable.txt").is_file()
    {
        return Some(root.to_path_buf());
    }
    if std::env::var_os("JIUDOWN_PORTABLE").is_some() || dir.join("portable.txt").is_file() {
        return Some(dir);
    }
    None
}

pub fn portable() -> bool {
    portable_root().is_some()
}

pub fn root() -> PathBuf {
    portable_root().unwrap_or_else(app_root)
}

pub fn data() -> PathBuf {
    root().join("data")
}

pub fn logs() -> PathBuf {
    root().join("logs")
}

pub fn bin() -> PathBuf {
    root().join("bin")
}

pub fn bin_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_owned()
    }
}

pub fn components() -> PathBuf {
    root().join("components")
}

pub fn default_download_dir() -> PathBuf {
    if let Some(root) = portable_root() {
        return root.join("Download");
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::FOLDERID_Downloads;
        if let Some(downloads) = known_folder(FOLDERID_Downloads) {
            return downloads.join("JiuDown");
        }
    }
    exe_dir().join("Download")
}

pub fn icon() -> PathBuf {
    let bundled = exe_dir().join("resources/app.ico");
    if bundled.is_file() {
        return bundled;
    }
    let embedded = exe_dir().join("app.ico");
    if embedded.is_file() {
        return embedded;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/app.ico")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_paths_share_one_root() {
        assert!(data().starts_with(root()));
        assert!(logs().starts_with(root()));
        assert!(bin().starts_with(root()));
        assert!(components().starts_with(root()));
    }
}
