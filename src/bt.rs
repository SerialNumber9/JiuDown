use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::Stdio,
};

use crate::{
    core::{TaskPatch, empty_patch, worker_command},
    model::{Config, Link, TorrentFile, TorrentManifest},
    runtime,
};

fn worker_path() -> PathBuf {
    let installed = crate::paths::bin().join("jiudown-bt.exe");
    if runtime::available(&installed) {
        installed
    } else {
        crate::paths::exe_dir().join("bin/jiudown-bt.exe")
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct WorkerUpdate {
    title: String,
    hash: String,
    files: Vec<TorrentFile>,
    progress: Option<f32>,
    speed: String,
    size: String,
    output: String,
    error: String,
}

fn worker(request: serde_json::Value, mut update: impl FnMut(WorkerUpdate)) -> Result<(), String> {
    let mut child = worker_command(&runtime::prepare(&worker_path())?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("无法启动种子下载组件：{error}"))?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    if let Err(error) = writeln!(input, "{request}") {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("无法提交种子任务：{error}"));
    }
    let mut failure = None;
    for line in BufReader::new(output).lines() {
        match line
            .ok()
            .and_then(|line| serde_json::from_str::<WorkerUpdate>(&line).ok())
        {
            Some(message) if message.error.is_empty() => update(message),
            Some(message) => failure = Some(message.error),
            None => {
                failure = Some("种子下载组件返回无效数据".to_owned());
                let _ = child.kill();
                break;
            }
        }
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    drop(input);
    match failure {
        Some(error) => Err(error),
        None if status.success() => Ok(()),
        None => Err(format!("种子下载组件异常退出：{status}")),
    }
}

pub fn probe(link: &Link, config: &Config) -> Result<(String, TorrentManifest), String> {
    if link.magnet() {
        require_direct(config)?;
    }
    let mut manifest = None;
    worker(
        serde_json::json!({ "Probe": true, "Magnet": link.url, "File": link.torrent_file }),
        |message| {
            if !message.files.is_empty() && !message.hash.is_empty() {
                manifest = Some((
                    display_name(&message.title),
                    TorrentManifest {
                        hash: message.hash,
                        files: message.files,
                    },
                ));
            }
        },
    )?;
    let (title, manifest) = manifest.ok_or("未能获取种子文件清单")?;
    Ok((
        if title.is_empty() || title == "-" {
            link.source()
        } else {
            title
        },
        manifest,
    ))
}

fn display_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control())
        .take(160)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn require_direct(config: &Config) -> Result<(), String> {
    if config.proxy.trim().is_empty() {
        Ok(())
    } else {
        Err("BT 下载不支持当前代理设置；请在允许直连时清空代理后重试".to_owned())
    }
}

fn lock_download(hash: &str) -> Result<fs::File, String> {
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("种子标识无效，请重新获取".to_owned());
    }
    let dir = crate::paths::data().join("bt-locks");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let guard = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("{hash}.lock")))
        .map_err(|error| error.to_string())?;
    guard
        .try_lock()
        .map_err(|error| format!("该种子已在下载，或无法锁定任务：{error}"))?;
    Ok(guard)
}

pub fn download(
    link: &Link,
    config: &Config,
    progress: impl Fn(TaskPatch),
) -> Result<PathBuf, String> {
    require_direct(config)?;
    let manifest = link
        .torrent_manifest
        .as_ref()
        .ok_or("请先获取种子文件清单")?;
    let selected = manifest
        .files
        .iter()
        .filter(|file| file.selected)
        .map(|file| file.index)
        .collect::<Vec<_>>();
    if selected.is_empty() {
        return Err("请至少勾选一个文件".to_owned());
    }
    let _guard = lock_download(&manifest.hash)?;
    let directory = std::path::absolute(&config.download_dir).map_err(|error| error.to_string())?;
    let mut output = None;
    worker(
        serde_json::json!({
            "Magnet": link.url,
            "File": link.torrent_file,
            "Directory": directory,
            "SpeedLimit": config.speed_limit,
            "Hash": manifest.hash,
            "Selected": selected,
        }),
        |message| {
            if !message.output.is_empty() {
                output = Some(PathBuf::from(message.output));
            }
            let title = display_name(&message.title);
            progress(TaskPatch {
                title: (!title.is_empty()).then_some(title),
                progress: message.progress,
                speed: (!message.speed.is_empty()).then_some(message.speed),
                size: (!message.size.is_empty()).then_some(message.size),
                ..empty_patch()
            });
        },
    )?;
    output.ok_or_else(|| "种子下载未返回保存位置".to_owned())
}
