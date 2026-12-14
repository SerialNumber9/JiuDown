use crate::{core::worker_command, model::Config, paths};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[allow(dead_code)]
pub(crate) fn binary() -> Option<PathBuf> {
    let name = paths::bin_name("N_m3u8DL-RE");
    let local = paths::bin().join(&name);
    if local.is_file() {
        return Some(local);
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[allow(dead_code)]
pub(crate) fn build_command(
    exe: &Path,
    url: &str,
    save_dir: &Path,
    save_name: &str,
    config: &Config,
    referer: Option<&str>,
) -> Command {
    let mut cmd = worker_command(exe);
    cmd.arg(url)
        .args(["--thread-count", "8", "--auto-select"])
        .arg("--save-dir")
        .arg(save_dir)
        .args(["--save-name", save_name]);
    let proxy = config.proxy.trim();
    if !proxy.is_empty() {
        cmd.args(["--custom-proxy", proxy]);
    }
    if let Some(referer) = referer.map(str::trim).filter(|value| !value.is_empty()) {
        cmd.args(["--header", &format!("Referer:{referer}")]);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_of(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn build_command_without_proxy_or_referer() {
        let config = Config::default();
        let cmd = build_command(
            Path::new("N_m3u8DL-RE"),
            "https://example.com/stream.m3u8",
            Path::new("D:/Downloads"),
            "video",
            &config,
            None,
        );
        assert_eq!(
            args_of(&cmd),
            vec![
                "https://example.com/stream.m3u8",
                "--thread-count",
                "8",
                "--auto-select",
                "--save-dir",
                "D:/Downloads",
                "--save-name",
                "video",
            ]
        );
    }

    #[test]
    fn build_command_with_proxy_and_referer() {
        let mut config = Config::default();
        config.proxy = "http://127.0.0.1:7890".to_owned();
        let cmd = build_command(
            Path::new("N_m3u8DL-RE"),
            "https://example.com/stream.m3u8",
            Path::new("D:/Downloads"),
            "video",
            &config,
            Some("https://example.com/watch"),
        );
        assert_eq!(
            args_of(&cmd),
            vec![
                "https://example.com/stream.m3u8",
                "--thread-count",
                "8",
                "--auto-select",
                "--save-dir",
                "D:/Downloads",
                "--save-name",
                "video",
                "--custom-proxy",
                "http://127.0.0.1:7890",
                "--header",
                "Referer:https://example.com/watch",
            ]
        );
    }

    #[test]
    fn build_command_ignores_blank_proxy_and_referer() {
        let mut config = Config::default();
        config.proxy = "   ".to_owned();
        let cmd = build_command(
            Path::new("N_m3u8DL-RE"),
            "https://example.com/stream.m3u8",
            Path::new("D:/Downloads"),
            "video",
            &config,
            Some("  "),
        );
        let args = args_of(&cmd);
        assert!(!args.iter().any(|arg| arg == "--custom-proxy"));
        assert!(!args.iter().any(|arg| arg == "--header"));
    }
}
