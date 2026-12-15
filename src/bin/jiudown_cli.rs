use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    sync::mpsc,
};

use jiudown::{
    core::{self, Core, Event},
    magnet_search,
    model::{Link, State, Task},
    paths, pixiv, routing, x_profile,
};
use serde_json::{Value, json};

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn positional(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg.as_str(), "--out" | "--proxy") {
            skip_next = true;
            continue;
        }
        if !arg.starts_with("--") {
            return Some(arg.clone());
        }
    }
    None
}

fn emit(ok: bool, command: &str, data: Value, error: Option<String>) -> ExitCode {
    let payload = if ok {
        json!({ "ok": true, "command": command, "data": data })
    } else {
        json!({
            "ok": false,
            "command": command,
            "error": error.unwrap_or_else(|| "unknown error".to_owned()),
        })
    };
    println!(
        "{}",
        serde_json::to_string(&payload).unwrap_or_else(|_| "{\"ok\":false}".to_owned())
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run(command: &str, rest: &[String]) -> Result<Value, String> {
    let mut config = core::load_config();
    if let Some(out) = arg_value(rest, "--out") {
        config.download_dir = out;
    }
    if let Some(proxy) = arg_value(rest, "--proxy") {
        config.proxy = proxy;
    }

    match command {
        "help" | "--help" | "-h" => Ok(json!({
            "binary": "jiudown-cli",
            "commands": ["help", "doctor", "read", "probe", "x-profile", "pixiv", "magnet-search", "get"],
            "flags": ["--out <dir>", "--proxy <url>", "--dynamic"],
        })),
        "doctor" => {
            let (tx, _rx) = core::events();
            let engine = Core::new(tx, config.clone());
            Ok(json!({
                "root": engine.root().to_string_lossy(),
                "download_dir": config.download_dir,
                "core_available": engine.core_available(),
                "ytdlp": engine.ytdlp().to_string_lossy(),
                "ffmpeg": engine.ffmpeg().to_string_lossy(),
            }))
        }
        "x-profile" => {
            let raw = positional(rest).ok_or_else(|| "X profile URL is required".to_owned())?;
            let url = routing::first_url(&raw).unwrap_or(raw);
            let ytdlp = paths::bin().join(paths::bin_name("yt-dlp"));
            let manifest = x_profile::discover(&url, &config, &ytdlp)?;
            serde_json::to_value(manifest).map_err(|e| e.to_string())
        }
        "pixiv" => {
            let raw = positional(rest)
                .ok_or_else(|| "Pixiv artwork/user URL or pid:<id> is required".to_owned())?;
            let url = routing::first_url(&raw).unwrap_or(raw);
            let manifest = pixiv::discover(&url, &config)?;
            serde_json::to_value(manifest).map_err(|e| e.to_string())
        }
        "magnet-search" => {
            let raw = positional(rest).ok_or_else(|| "catalog code is required".to_owned())?;
            let url = routing::first_url(&raw)
                .filter(|u| u.starts_with("magnet-search://"))
                .unwrap_or_else(|| format!("magnet-search://{}", raw.trim().to_ascii_uppercase()));
            let manifest = magnet_search::discover(&url, &config)?;
            serde_json::to_value(manifest).map_err(|e| e.to_string())
        }
        "read" | "probe" => {
            let raw = positional(rest).ok_or_else(|| "URL or code is required".to_owned())?;
            let url = routing::first_url(&raw)
                .ok_or_else(|| "no supported URL or catalog code found".to_owned())?;
            config.web_scraping.enabled = true;
            if has_flag(rest, "--dynamic") {
                config.web_scraping.dynamic = true;
            }
            let (tx, rx) = core::events();
            let engine = Core::new(tx, config);
            let link = Link::new(url, 0);
            let id = link.id.clone();
            engine.resolve(&link);
            wait_probe(&rx, &id)
        }
        "get" => {
            let raw = positional(rest).ok_or_else(|| "URL or code is required".to_owned())?;
            let url = routing::first_url(&raw)
                .ok_or_else(|| "no supported URL or catalog code found".to_owned())?;
            let (tx, rx) = core::events();
            let engine = Core::new(tx, config);
            let mut link = Link::new(url, 0);
            let id = link.id.clone();
            engine.resolve(&link);
            loop {
                match rx.recv() {
                    Ok(Event::FileResolved(eid, resource, sig)) if eid == id => {
                        link.title = resource.name.clone();
                        link.page_resource = Some(resource);
                        link.detected_file = sig;
                        link.busy = false;
                        link.resolved = true;
                        break;
                    }
                    Ok(Event::Resolved(eid, Ok(resolved))) if eid == id => {
                        link.title = resolved.title;
                        link.levels = resolved.levels;
                        link.images = resolved.images;
                        link.media_backend = resolved.media_backend;
                        link.busy = false;
                        link.resolved = true;
                        break;
                    }
                    Ok(Event::Resolved(eid, Err(err))) if eid == id => return Err(err),
                    Ok(Event::PageResolved(eid, Ok(manifest))) if eid == id => {
                        return serde_json::to_value(manifest).map_err(|e| e.to_string());
                    }
                    Ok(Event::PageResolved(eid, Err(err))) if eid == id => return Err(err),
                    Ok(Event::TorrentResolved(eid, Ok((title, manifest)))) if eid == id => {
                        link.title = title;
                        link.torrent_manifest = Some(manifest);
                        link.busy = false;
                        link.resolved = true;
                        break;
                    }
                    Ok(Event::TorrentResolved(eid, Err(err))) if eid == id => return Err(err),
                    Ok(_) => {}
                    Err(_) => return Err("resolver channel closed".to_owned()),
                }
            }
            let task = Task::new(link);
            let task_id = task.id.clone();
            engine.start(&task);
            let mut output_path = PathBuf::new();
            loop {
                match rx.recv() {
                    Ok(Event::Progress(eid, patch)) if eid == task_id => {
                        if let Some(out) = patch.output {
                            output_path = PathBuf::from(out);
                        }
                        if patch.state == Some(State::Done) {
                            return Ok(json!({
                                "status": "done",
                                "title": task.link.title,
                                "output": output_path.to_string_lossy(),
                            }));
                        }
                        if patch.state == Some(State::Failed) {
                            return Err(patch.error.unwrap_or_else(|| "download failed".to_owned()));
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return Err("download channel closed".to_owned()),
                }
            }
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn wait_probe(rx: &mpsc::Receiver<Event>, id: &str) -> Result<Value, String> {
    loop {
        match rx.recv() {
            Ok(Event::FileResolved(eid, resource, _)) if eid == id => {
                return Ok(json!({ "kind": "file", "resource": resource }));
            }
            Ok(Event::Resolved(eid, Ok(resolved))) if eid == id => {
                return Ok(json!({
                    "kind": "media",
                    "title": resolved.title,
                    "levels": resolved.levels,
                    "images": resolved.images,
                }));
            }
            Ok(Event::Resolved(eid, Err(err))) if eid == id => return Err(err),
            Ok(Event::PageResolved(eid, Ok(manifest))) if eid == id => {
                return Ok(json!({ "kind": "page", "manifest": manifest }));
            }
            Ok(Event::PageResolved(eid, Err(err))) if eid == id => return Err(err),
            Ok(Event::TorrentResolved(eid, Ok((title, manifest)))) if eid == id => {
                return Ok(json!({ "kind": "torrent", "title": title, "manifest": manifest }));
            }
            Ok(Event::TorrentResolved(eid, Err(err))) if eid == id => return Err(err),
            Ok(_) => {}
            Err(_) => return Err("resolver channel closed".to_owned()),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    match run(command, rest) {
        Ok(data) => emit(true, command, data, None),
        Err(err) => emit(false, command, Value::Null, Some(err)),
    }
}
