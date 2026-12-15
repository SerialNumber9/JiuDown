//! The Windows launcher supplies a pinned component manager. Standalone and
//! offline bundles keep using their existing bin directory without downloads.
use std::{env, path::PathBuf, sync::OnceLock};

pub fn managed() -> bool {
    env::var_os("JIUDOWN_RUNTIME_MANAGER").is_some()
}

pub fn ensure(component: &str) -> Result<(), String> {
    static SCRAPE: OnceLock<Result<(), String>> = OnceLock::new();
    static BT: OnceLock<Result<(), String>> = OnceLock::new();
    static PROJECT: OnceLock<Result<(), String>> = OnceLock::new();
    static MEDIA: OnceLock<Result<(), String>> = OnceLock::new();
    let Some(manager) = env::var_os("JIUDOWN_RUNTIME_MANAGER") else {
        return Ok(());
    };
    let slot = match component {
        "scrape" => &SCRAPE,
        "bt" => &BT,
        "project" => &PROJECT,
        "media" => &MEDIA,
        _ => return Err(format!("unknown component {component}")),
    };
    slot.get_or_init(|| {
        let shell = PathBuf::from(env::var_os("SystemRoot").ok_or("missing SystemRoot")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = crate::core::worker_command(&shell)
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(manager)
            .arg(component)
            .output()
            .map_err(|err| err.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "{component} setup failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    })
    .clone()
}
