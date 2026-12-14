use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use crate::{
    audio_format::AudioSource,
    core::Event,
    matroska,
    model::{Config, Link, PageResource},
    paths, routing,
};

mod probe;
mod resume;
mod transfer;

pub(crate) use probe::{
    Inspection, Representation, inspect, inspect_response, prefix_request, read_prefix,
};

pub(crate) fn identity_encoding(response: &reqwest::blocking::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .is_none_or(|value| {
            value
                .to_str()
                .is_ok_and(|value| value.trim().eq_ignore_ascii_case("identity"))
        })
}

pub(crate) fn strong_etag(response: &reqwest::blocking::Response) -> Option<&str> {
    response
        .headers()
        .get(reqwest::header::ETAG)?
        .to_str()
        .ok()
        .filter(|value| valid_etag(value))
}

fn valid_etag(value: &str) -> bool {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .is_some_and(|opaque| {
            opaque.len() <= 1024
                && opaque
                    .bytes()
                    .all(|byte| byte == 0x21 || (0x23..=0x7e).contains(&byte))
        })
}

pub(crate) fn client(
    config: &Config,
    timeout: Duration,
) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .referer(false)
        .redirect(reqwest::redirect::Policy::limited(8));
    builder = if config.proxy.trim().is_empty() {
        builder.no_proxy()
    } else {
        builder.proxy(reqwest::Proxy::all(&config.proxy).map_err(|error| error.to_string())?)
    };
    builder.build().map_err(|error| error.to_string())
}

fn response(link: &Link, config: &Config) -> Result<reqwest::blocking::Response, String> {
    with_referer(
        client(config, Duration::from_secs(120))?.get(&link.url),
        link,
    )
    .send()
    .and_then(reqwest::blocking::Response::error_for_status)
    .map_err(|error| format!("无法获取网页资源：{}", error.without_url()))
}

pub(crate) fn with_referer(
    request: reqwest::blocking::RequestBuilder,
    link: &Link,
) -> reqwest::blocking::RequestBuilder {
    if let Some(resource) = &link.page_resource
        && !resource.referer.is_empty()
    {
        request.header(reqwest::header::REFERER, &resource.referer)
    } else {
        request
    }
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

fn is_attachment(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("attachment"))
}

pub fn resource(link: &Link, inspection: &Inspection) -> PageResource {
    let kind = url::Url::parse(&link.url)
        .ok()
        .and_then(|url| routing::kind(&url))
        .filter(|kind| matches!(*kind, "image" | "file"))
        .unwrap_or("file");
    let mut resource = link.page_resource.clone().unwrap_or_else(|| PageResource {
        category: None,
        url: link.url.clone(),
        name: inspection
            .name
            .clone()
            .unwrap_or_else(|| filename(&link.url)),
        kind: kind.to_owned(),
        referer: String::new(),
        selected: true,
    });
    if !matches!(resource.kind.as_str(), "file" | "image") {
        resource.kind = kind.to_owned();
    }
    if let Some(kind) = inspection.file {
        resource.kind = kind.kind().to_owned();
        if let Some(name) = &inspection.name {
            resource.name = name.clone();
        }
    }
    if resource
        .category
        .is_some_and(|c| c.route() != resource.kind)
    {
        resource.category = None;
    }
    resource
}

pub(crate) fn url_filename(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut path| path.next_back())
                .map(str::to_owned)
        })
        .map(|name| {
            percent_encoding::percent_decode_str(&name)
                .decode_utf8_lossy()
                .into_owned()
        })
        .unwrap_or_default()
}

fn filename(url: &str) -> String {
    sanitize_name(&url_filename(url))
}

fn sanitize_name(name: &str) -> String {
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

fn response_filename(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let value = headers
        .get(reqwest::header::CONTENT_DISPOSITION)?
        .to_str()
        .ok()?;
    let parameters = value
        .split(';')
        .skip(1)
        .filter_map(|part| part.trim().split_once('='));
    let mut plain = None;
    for (key, value) in parameters {
        if key.eq_ignore_ascii_case("filename*")
            && let Some((charset, rest)) = value.split_once('\'')
            && charset.eq_ignore_ascii_case("UTF-8")
            && let Some((_, encoded)) = rest.split_once('\'')
        {
            return percent_encoding::percent_decode_str(encoded)
                .decode_utf8()
                .ok()
                .map(|name| sanitize_name(&name))
                .or(plain);
        }
        if key.eq_ignore_ascii_case("filename") {
            plain = Some(sanitize_name(value.trim().trim_matches('"')));
        }
    }
    plain
}

pub fn download(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    transfer::download_to(id, link, config, tx, Path::new(&config.download_dir))
}

pub(crate) fn download_mp4(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    folder: &Path,
) -> Result<PathBuf, String> {
    transfer::download_into(id, link, config, tx, folder, transfer::Destination::Mp4)
}

pub(crate) fn download_matroska(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    folder: &Path,
    source: matroska::Source,
) -> Result<PathBuf, String> {
    transfer::download_into(
        id,
        link,
        config,
        tx,
        folder,
        transfer::Destination::Matroska(source),
    )
}

pub(crate) fn download_audio(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    folder: &Path,
    source: AudioSource,
    verify_channels: bool,
) -> Result<PathBuf, String> {
    transfer::download_into(
        id,
        link,
        config,
        tx,
        folder,
        transfer::Destination::Audio {
            source,
            verify_channels,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::transfer::download_to;
    use super::*;
    use crate::model::PageResource;
    use std::{io::Write, net::TcpListener, sync::mpsc, thread};

    fn serve(content_type: &str, body: Vec<u8>) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/asset.pdf?token=example",
            listener.local_addr().unwrap()
        );
        let content_type = content_type.to_owned();
        let server = thread::spawn(move || {
            loop {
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
                let text = String::from_utf8(request).unwrap();
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {}\r\nConnection: close\r\n\r\n",
                    body.len(),
                    content_type
                )
                .unwrap();
                if text.starts_with("HEAD ") {
                    continue;
                }
                socket.write_all(&body).unwrap();
                return text;
            }
        });
        (url, server)
    }

    #[test]
    fn downloaded_asset_keeps_bytes_referer_and_atomic_output() {
        let bytes = (0..160_000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        let (url, server) = serve("application/pdf", bytes.clone());
        let mut link = Link::new(url.clone(), 0);
        link.page_resource = Some(PageResource {
            category: None,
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
        let leftovers = fs::read_dir(output.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, if cfg!(windows) { 1 } else { 2 });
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
        assert_eq!(
            fs::read_dir(folder.join("网页资源")).unwrap().count(),
            usize::from(!cfg!(windows))
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[ignore = "run tools/verify_asset.py against the release test executable"]
    fn transfer_fixture() {
        let read = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = read("JIUDOWN_ASSET_URL");
        let mut link = Link::new(url.clone(), 0);
        link.page_resource = Some(PageResource {
            category: None,
            url,
            name: String::new(),
            kind: "file".to_owned(),
            referer: read("JIUDOWN_ASSET_REFERER"),
            selected: true,
        });
        let config = Config {
            download_dir: read("JIUDOWN_ASSET_OUT"),
            ..Config::default()
        };
        let (tx, _) = mpsc::channel();
        let result = download(&link.id, &link, &config, &tx);
        if let Ok(expected) = std::env::var("JIUDOWN_ASSET_FAIL") {
            let error = result.unwrap_err();
            assert!(error.contains(&expected), "{error}");
        } else {
            println!("JIUDOWN_ASSET {}", result.unwrap().display());
        }
    }
}
