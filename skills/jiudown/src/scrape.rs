use std::{
    fs,
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, Instant},
};

use crate::{
    core::{Event, TaskPatch, empty_patch, worker_command},
    model::{Config, Link, PageManifest},
    paths,
};

pub fn probe(url: &str, config: &Config) -> Result<PageManifest, String> {
    crate::runtime::ensure("scrape")?;
    let executable = paths::bin().join("jiudown-scrape.exe");
    let mut child = worker_command(&executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("无法启动网页抓取组件：{error}"))?;
    let request = serde_json::json!({
        "url": url, "proxy": config.proxy, "dynamic": config.scrape_dynamic,
    });
    let mut input = child.stdin.take().expect("piped stdin");
    if let Err(error) = writeln!(input, "{request}") {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.to_string());
    }
    drop(input);
    let output = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(output)
            .take(32 * 1024 * 1024)
            .read_to_string(&mut line);
        let _ = tx.send(result.map(|_| line));
    });
    let result = rx.recv_timeout(Duration::from_secs(75));
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    let contents = result
        .map_err(|_| "网页抓取超时，请稍后重试".to_owned())?
        .map_err(|error| error.to_string())?;
    let value: serde_json::Value =
        serde_json::from_str(&contents).map_err(|_| "网页抓取组件返回无效数据".to_owned())?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.to_owned());
    }
    if !status.success() {
        return Err("网页抓取组件异常退出".to_owned());
    }
    let manifest: PageManifest =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    if manifest.resources.is_empty() {
        return Err("网页没有可下载的资源".to_owned());
    }
    Ok(manifest)
}

fn client(config: &Config) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::limited(8));
    builder = if config.proxy.trim().is_empty() {
        builder.no_proxy()
    } else {
        builder.proxy(reqwest::Proxy::all(&config.proxy).map_err(|error| error.to_string())?)
    };
    builder.build().map_err(|error| error.to_string())
}

fn response(link: &Link, config: &Config) -> Result<reqwest::blocking::Response, String> {
    let mut request = client(config)?.get(&link.url);
    if let Some(resource) = &link.page_resource {
        request = request.header(reqwest::header::REFERER, &resource.referer);
    }
    request
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| format!("无法获取网页资源：{error}"))
}

pub fn torrent_file(link: &Link, config: &Config) -> Result<PathBuf, String> {
    let mut bytes = Vec::new();
    response(link, config)?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("种子文件超过 16 MiB".to_owned());
    }
    let folder = paths::data().join("web-torrents");
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let target = folder.join(format!("{}.torrent", link.id));
    fs::write(&target, bytes).map_err(|error| error.to_string())?;
    Ok(target)
}

fn filename(url: &str) -> String {
    let name = url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut path| path.next_back())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "resource".to_owned());
    let name: String = name
        .chars()
        .filter(|ch| !ch.is_control())
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .take(100)
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "resource".to_owned()
    } else {
        name.to_owned()
    }
}

pub fn download(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    download_to(id, link, config, tx, Path::new(&config.download_dir))
}

fn download_to(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    base: &Path,
) -> Result<PathBuf, String> {
    let directory = base.join("网页资源");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let target = directory.join(format!("{}-{}", id, filename(&link.url)));
    let partial = directory.join(format!("{id}.part"));
    let mut response = response(link, config)?;
    if response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"))
    {
        return Err("资源返回的是网页而不是文件，请重新抓取".to_owned());
    }
    let total = response.content_length();
    let mut file = fs::File::create(&partial).map_err(|error| error.to_string())?;
    let mut buffer = [0u8; 64 * 1024];
    let mut written = 0u64;
    let started = Instant::now();
    let mut last_update = started;
    loop {
        let read = response
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
        written += read as u64;
        if config.speed_limit > 0 {
            let wait =
                Duration::from_secs_f64(written as f64 / (config.speed_limit as f64 * 1024.0));
            if let Some(delay) = wait.checked_sub(started.elapsed()) {
                thread::sleep(delay.min(Duration::from_secs(60)));
            }
        }
        if last_update.elapsed() >= Duration::from_millis(250) {
            let _ = tx.send(Event::Progress(
                id.to_owned(),
                TaskPatch {
                    progress: total
                        .filter(|total| *total > 0)
                        .map(|total| (written as f32 / total as f32).clamp(0.0, 1.0)),
                    speed: Some(format!(
                        "{:.1} KiB/s",
                        written as f64 / 1024.0 / started.elapsed().as_secs_f64().max(0.001)
                    )),
                    size: Some(format!("{:.2} MiB", written as f64 / 1_048_576.0)),
                    ..empty_patch()
                },
            ));
            last_update = Instant::now();
        }
    }
    if total.is_some_and(|size| size != written) {
        return Err("网页资源下载不完整，可重试".to_owned());
    }
    file.sync_all().map_err(|error| error.to_string())?;
    drop(file);
    fs::rename(&partial, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PageResource;
    use std::net::TcpListener;

    fn serve(content_type: &str, body: Vec<u8>) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/asset.pdf?token=example",
            listener.local_addr().unwrap()
        );
        let content_type = content_type.to_owned();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {}\r\nConnection: close\r\n\r\n", body.len(), content_type).unwrap();
            socket.write_all(&body).unwrap();
            String::from_utf8(request).unwrap()
        });
        (url, server)
    }

    #[test]
    fn downloaded_asset_keeps_bytes_referer_and_atomic_output() {
        let bytes = (0..160_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let (url, server) = serve("application/pdf", bytes.clone());
        let mut link = Link::new(url.clone(), 0);
        link.page_resource = Some(PageResource {
            url,
            kind: "file".to_owned(),
            name: "Report".to_owned(),
            referer: "https://example.org/page".to_owned(),
            selected: true,
        });
        let folder = std::env::temp_dir().join(format!("jiudown-scrape-{}", uuid::Uuid::new_v4()));
        let (tx, _) = mpsc::channel();
        let output = download_to(&link.id, &link, &Config::default(), &tx, &folder).unwrap();
        let request = server.join().unwrap();
        assert!(
            request
                .to_lowercase()
                .contains("referer: https://example.org/page\r\n")
        );
        assert!(request.starts_with("GET /asset.pdf?token=example HTTP/1.1"));
        assert_eq!(fs::read(&output).unwrap(), bytes);
        assert!(output.starts_with(folder.join("网页资源")));
        assert!(
            !output
                .parent()
                .unwrap()
                .join(format!("{}.part", link.id))
                .exists()
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn html_error_page_is_never_saved_as_an_asset() {
        let (url, server) = serve(
            "text/html; charset=utf-8",
            b"<p>Login required</p>".to_vec(),
        );
        let link = Link::new(url, 0);
        let folder = std::env::temp_dir().join(format!("jiudown-scrape-{}", uuid::Uuid::new_v4()));
        let (tx, _) = mpsc::channel();
        let error = download_to(&link.id, &link, &Config::default(), &tx, &folder).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("网页而不是文件"));
        assert_eq!(fs::read_dir(folder.join("网页资源")).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }
}
