use std::path::Path;

pub(crate) struct Browser {
    pub key: &'static str,
    pub label: &'static str,
    executable: &'static str,
}

pub(crate) const BROWSERS: &[Browser] = &[
    Browser {
        key: "edge",
        label: "Microsoft Edge",
        executable: "msedge.exe",
    },
    Browser {
        key: "chrome",
        label: "Google Chrome",
        executable: "chrome.exe",
    },
    Browser {
        key: "firefox",
        label: "Firefox",
        executable: "firefox.exe",
    },
    Browser {
        key: "brave",
        label: "Brave",
        executable: "brave.exe",
    },
    Browser {
        key: "opera",
        label: "Opera",
        executable: "opera.exe",
    },
    Browser {
        key: "vivaldi",
        label: "Vivaldi",
        executable: "vivaldi.exe",
    },
    Browser {
        key: "chromium",
        label: "Chromium",
        executable: "chromium.exe",
    },
];

fn from_executable(path: &Path) -> Option<&'static Browser> {
    let name = path.file_name()?.to_str()?;
    BROWSERS
        .iter()
        .find(|b| name.eq_ignore_ascii_case(b.executable))
}

#[derive(Clone, Copy)]
pub(crate) enum SessionIssue {
    Database,
    Decryption,
    Missing,
}

impl SessionIssue {
    pub(crate) fn from_error(error: &str) -> Option<Self> {
        let message = error.to_ascii_lowercase();
        if message.contains("could not copy") && message.contains("cookie database") {
            Some(Self::Database)
        } else if message.contains("failed to decrypt with dpapi")
            || message.contains("failed to decrypt cookie")
        {
            Some(Self::Decryption)
        } else if (message.contains("could not find") || message.contains("could not locate"))
            && message.contains("cookies database")
        {
            Some(Self::Missing)
        } else {
            None
        }
    }

    pub(crate) fn message(self, selected: &str) -> String {
        let key = selected.split([':', '+']).next().unwrap_or("").trim();
        let browser = BROWSERS
            .iter()
            .find(|b| b.key.eq_ignore_ascii_case(key))
            .map_or("所选浏览器", |b| b.label);
        match self {
            Self::Database => format!(
                "无法读取{browser}的登录状态，浏览器可能正在占用数据文件。请完全退出该浏览器后重试，或到「设置 → 网络」切换到已登录该网站的其他浏览器。"
            ),
            Self::Decryption => format!(
                "下载组件无法使用{browser}保护的登录状态。请在其他浏览器确认能播放原帖，再到「设置 → 网络」选择该浏览器。"
            ),
            Self::Missing => {
                format!("未找到{browser}的登录配置。请在「设置 → 网络」检查所选浏览器和配置文件。")
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn system_default() -> Option<&'static Browser> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::{
        Win32::UI::Shell::{ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocQueryStringW},
        core::{PWSTR, w},
    };
    let mut len = 0;
    unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            None,
            &mut len,
        )
        .ok()
        .ok()?;
        if !(2..=32768).contains(&len) {
            return None;
        }
        let mut buffer = vec![0u16; len as usize];
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
        .ok()
        .ok()?;
        let end = buffer.iter().position(|&c| c == 0)?;
        from_executable(Path::new(&OsString::from_wide(&buffer[..end])))
    }
}

#[cfg(not(windows))]
pub(crate) fn system_default() -> Option<&'static Browser> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chromium_errors_name_the_selected_browser_and_hide_private_paths() {
        let issue =
            SessionIssue::from_error("ERROR: Could not copy Chrome cookie database").unwrap();
        let message = issue.message("edge:PrivateProfile");
        assert!(message.contains("Microsoft Edge") && !message.contains("PrivateProfile"));
        assert!(
            SessionIssue::from_error("Failed to decrypt with DPAPI")
                .unwrap()
                .message("chrome")
                .contains("保护")
        );
        assert!(SessionIssue::from_error("HTTP Error 403: Forbidden").is_none());
    }
    #[test]
    fn matches_registered_executable_names_only() {
        assert_eq!(
            from_executable(Path::new("bin/Chrome.EXE")).unwrap().key,
            "chrome"
        );
        assert!(from_executable(Path::new("bin/other-chrome.exe")).is_none());
        assert!(from_executable(Path::new("firefox.exe/launcher.exe")).is_none());
    }
}
