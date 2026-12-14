use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use tempfile::TempDir;

use crate::process::{self, OwnedChild};

use super::{cdp::Connection, proxy};

pub(super) struct Browser {
    pub cdp: Connection,
    process: OwnedChild,
    _profile: Option<TempDir>,
}

impl Browser {
    pub fn close(&mut self) {
        let _ = self.cdp.send(None, "Browser.close", json!({}));
        let limit = Instant::now() + Duration::from_millis(750);
        while Instant::now() < limit {
            match self.process.child.try_wait() {
                Ok(None) => thread::sleep(Duration::from_millis(25)),
                _ => return,
            }
        }
        let _ = self.process.child.kill();
        let _ = self.process.child.wait();
    }
}

#[cfg(windows)]
fn browser_path() -> Option<PathBuf> {
    for base in ["PROGRAMFILES(X86)", "PROGRAMFILES", "LOCALAPPDATA"] {
        let Some(base) = env::var_os(base) else {
            continue;
        };
        for relative in [
            "Microsoft/Edge/Application/msedge.exe",
            "Google/Chrome/Application/chrome.exe",
        ] {
            let candidate = Path::new(&base).join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(unix)]
fn browser_path() -> Option<PathBuf> {
    let candidates = [
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/microsoft-edge",
        "/snap/bin/chromium",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
    ];
    for path in candidates {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            for bin in [
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
                "microsoft-edge",
            ] {
                let candidate = dir.join(bin);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn endpoint(profile: &Path) -> Option<(u16, String)> {
    let contents = fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let mut lines = contents.lines();
    let port: u16 = lines.next()?.parse().ok()?;
    let path = lines.next()?.strip_prefix("/devtools/browser/")?;
    if port == 0 || path.is_empty() || !path.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return None;
    }
    Some((port, format!("/devtools/browser/{path}")))
}

pub(super) fn open(proxy: &str) -> Result<Browser, String> {
    let profile = tempfile::Builder::new()
        .prefix("jiudown-browser-")
        .tempdir()
        .map_err(|err| err.to_string())?;
    let path = profile.path().to_path_buf();
    let mut browser = open_dir(proxy, &path, true)?;
    browser._profile = Some(profile);
    Ok(browser)
}

pub(super) fn open_persistent(
    proxy: &str,
    profile_dir: &Path,
    headless: bool,
) -> Result<Browser, String> {
    fs::create_dir_all(profile_dir).map_err(|err| err.to_string())?;
    for stale in [
        "DevToolsActivePort",
        "SingletonLock",
        "SingletonCookie",
        "SingletonSocket",
        "lockfile",
    ] {
        let _ = fs::remove_file(profile_dir.join(stale));
    }
    open_dir(proxy, profile_dir, headless)
}

fn open_dir(proxy: &str, profile_dir: &Path, headless: bool) -> Result<Browser, String> {
    let Some(browser) = browser_path() else {
        return Err("动态网页抓取需要安装 Edge 或 Chrome".to_owned());
    };
    let (proxy, auth) = proxy::prepare(proxy)?;
    let mut data_arg = OsString::from("--user-data-dir=");
    data_arg.push(profile_dir);
    let mut command = process::command(&browser);
    if headless {
        command.arg("--headless=new");
    }
    command
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-extensions",
            "--disable-component-extensions-with-background-pages",
            "--disable-sync",
            "--disable-component-update",
            "--no-service-autorun",
            "--disable-features=SpareRendererForSitePerProcess",
            "--renderer-process-limit=4",
            "--remote-debugging-port=0",
            "--remote-debugging-address=127.0.0.1",
        ])
        .arg(data_arg)
        .arg(proxy)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if headless {
        command.arg("--no-startup-window");
    }
    let mut process = process::spawn_owned(command)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let (port, path) = loop {
        if let Some(endpoint) = endpoint(profile_dir) {
            break endpoint;
        }
        if process
            .child
            .try_wait()
            .map_err(|err| err.to_string())?
            .is_some()
        {
            return Err("浏览器在启动动态抓取时退出".to_owned());
        }
        if Instant::now() >= deadline {
            return Err("浏览器启动超时".to_owned());
        }
        thread::sleep(Duration::from_millis(35));
    };
    let cdp = Connection::open(port, &path, auth)?;
    Ok(Browser {
        cdp,
        process,
        _profile: None,
    })
}
