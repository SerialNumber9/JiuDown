mod bt;
mod core;
mod magnet_search;
mod model;
mod paths;
mod runtime;
mod scrape;
mod session;
mod x_profile;

use std::{fs, path::PathBuf, process::ExitCode};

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

fn envelope(ok: bool, command: &str, data: Value, error: Option<String>) -> Value {
    let mut value = json!({"ok": ok, "command": command});
    if let Some(obj) = value.as_object_mut() {
        if ok {
            obj.insert("data".to_owned(), data);
        } else {
            obj.insert(
                "error".to_owned(),
                json!({"code": "download_failed", "message": error.unwrap_or_default()}),
            );
        }
    }
    value
}

fn output(value: Value) -> ExitCode {
    println!(
        "{}",
        serde_json::to_string(&value).unwrap_or_else(|_| "{\"ok\":false}".to_owned())
    );
    if value["ok"].as_bool().unwrap_or(false) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn load_config() -> model::Config {
    core::load_config()
}

fn run(command: &str, rest: &[String]) -> Result<Value, String> {
    match command {
        "help" | "--help" | "-h" => Ok(json!({
            "commands": ["doctor", "read", "fetch", "probe", "x-profile", "magnet-search", "download", "status", "config", "records", "install-runtime"],
        })),
        "x-profile" => {
            let url = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .ok_or_else(|| "invalid_url: X profile URL is required".to_owned())?;
            x_profile::discover(&url, &load_config())
        }
        "magnet-search" => {
            let query = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .ok_or_else(|| "invalid_query: catalog code or keyword is required".to_owned())?;
            magnet_search::search(&query, &load_config())
        }
        "doctor" => Ok(session::doctor()),
        "read" => {
            let url = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .ok_or_else(|| "invalid_url: URL is required".to_owned())?;
            session::read_page(&url, has_flag(rest, "--dynamic"))
        }
        "fetch" => {
            let url = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .cloned()
                .ok_or_else(|| "invalid_url: URL is required".to_owned())?;
            session::fetch_page(
                &url,
                has_flag(rest, "--dynamic"),
                arg_value(rest, "--out").as_deref(),
            )
        }
        "probe" => {
            let scrape = has_flag(rest, "--scrape-page") || has_flag(rest, "--page");
            let torrent = arg_value(rest, "--torrent-file").map(PathBuf::from);
            let url = rest
                .iter()
                .find(|a| {
                    !a.starts_with("--")
                        && Some(a.as_str()) != torrent.as_ref().and_then(|p| p.to_str())
                })
                .cloned()
                .ok_or_else(|| "invalid_url: URL is required".to_owned())
                .and_then(|u| session::normalize_url(&u))?;
            let s = session::Session::new(load_config());
            s.probe(&url, scrape, torrent)
                .map(|r| session::probe_json(&r))
        }
        "download" => {
            let progress = has_flag(rest, "--progress-json");
            if let Some(path) = arg_value(rest, "--resources") {
                let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
                let plan: Value = serde_json::from_str(&text)
                    .map_err(|e| format!("invalid resources plan: {e}"))?;
                let s = session::Session::new(load_config());
                return s.download_resources(&plan, progress);
            }
            let spec_value = if let Some(path) = arg_value(rest, "--spec") {
                let text = if path == "-" {
                    use std::io::Read;
                    let mut buf = String::new();
                    std::io::stdin()
                        .read_to_string(&mut buf)
                        .map_err(|e| e.to_string())?;
                    buf
                } else {
                    fs::read_to_string(&path).map_err(|e| e.to_string())?
                };
                serde_json::from_str(&text).map_err(|e| format!("invalid spec: {e}"))?
            } else {
                let url = rest
                    .iter()
                    .find(|a| !a.starts_with("--"))
                    .cloned()
                    .ok_or_else(|| "invalid_url: URL is required".to_owned())?;
                let mut spec = json!({"url": url});
                if let Some(v) = arg_value(rest, "--quality") {
                    spec["quality"] = json!(v);
                }
                if let Some(v) = arg_value(rest, "--format") {
                    spec["format"] = json!(v);
                    spec["default_format"] = json!(v);
                }
                if let Some(v) = arg_value(rest, "--channel") {
                    spec["channel"] = json!(
                        v.parse::<usize>()
                            .map_err(|_| "invalid channel".to_owned())?
                    );
                }
                if let Some(v) = arg_value(rest, "--torrent-file") {
                    spec["torrent_file"] = json!(v);
                }
                if has_flag(rest, "--scrape-page") || has_flag(rest, "--page") {
                    spec["scrape_page"] = json!(true);
                }
                spec
            };
            let job_id = uuid::Uuid::new_v4().to_string();
            let s = session::Session::new(load_config());
            s.download_spec(&spec_value, progress, &job_id)
        }
        "status" => Ok(session::status(rest.first().map(String::as_str))),
        "config" => match rest.first().map(String::as_str) {
            Some("get") | Some("show") | None => Ok(session::config_show(&load_config())),
            Some("set") => {
                let key = rest
                    .get(1)
                    .ok_or_else(|| "config key required".to_owned())?;
                let value = rest
                    .get(2)
                    .ok_or_else(|| "config value required".to_owned())?;
                let mut config = load_config();
                session::config_set(&mut config, key, value)
            }
            Some("path") => {
                Ok(json!({"path": paths::data().join("config.json").to_string_lossy()}))
            }
            Some(other) => Err(format!("unknown config command: {other}")),
        },
        "records" => Ok(session::records_list()),
        "install-runtime" => {
            if !has_flag(rest, "--yes") {
                Err("install-runtime requires --yes".to_owned())
            } else {
                for component in ["scrape", "bt", "media", "project"] {
                    runtime::ensure(component)?;
                }
                let report = session::doctor();
                if report["missing"].as_array().is_some_and(Vec::is_empty) {
                    Ok(report)
                } else {
                    Err(format!("missing components: {}", report["missing"]))
                }
            }
        }
        other => Err(format!("unknown command: {other}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().cloned().unwrap_or_else(|| "help".to_owned());
    let rest = args.get(1..).unwrap_or_default();
    match run(&command, rest) {
        Ok(data) => output(envelope(true, &command, data, None)),
        Err(error) => output(envelope(false, &command, Value::Null, Some(error))),
    }
}
