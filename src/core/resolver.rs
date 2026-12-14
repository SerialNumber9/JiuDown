use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Sender, SyncSender},
    },
    thread,
};

use super::{Event, audio, dash, friendly, gallery, hls, media, progressive, web_video};
use crate::{
    browser_choice::SessionIssue,
    bt,
    http_asset::{self, Representation},
    model::{Config, Link, PageManifest, PageResource},
    page_resources::{Category, Focus},
    routing::{self, Route},
    runtime, scrape,
    static_page::{self, Scan},
};

pub(super) struct Request {
    pub link: Link,
    pub config: Config,
    pub ytdlp: PathBuf,
}

pub(super) fn start(events: Sender<Event>) -> SyncSender<Request> {
    let (queue, pending) = mpsc::sync_channel::<Request>(512);
    let pending = Arc::new(Mutex::new(pending));
    let workers = thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(2, 6))
        .unwrap_or(2);
    for _ in 0..workers {
        let pending = pending.clone();
        let events = events.clone();
        thread::spawn(move || {
            loop {
                let job = pending.lock().expect("resolve queue").recv();
                let Ok(job) = job else { break };
                if events.send(resolve(job)).is_err() {
                    break;
                }
            }
        });
    }
    queue
}

pub(super) fn resolve(request: Request) -> Event {
    let Request {
        mut link,
        config,
        ytdlp,
    } = request;
    let id = link.id.clone();
    let mut route = routing::classify(&link);
    let mut evidence = http_asset::Inspection::default();
    let collect_page = config.web_scraping.enabled;
    let mut discovery_error = None;
    if route == Route::Inspect {
        evidence = http_asset::inspect(&link, &config).unwrap_or_default();
        route = inspected_route(evidence.representation);
        if route == Route::Inspect
            && link
                .page_resource
                .as_ref()
                .is_some_and(|resource| matches!(resource.kind.as_str(), "video" | "audio"))
        {
            route = Route::Media;
        }
        if route == Route::Inspect && collect_page {
            route = match static_page::scan(&link, &config) {
                Ok(Scan::Feed(manifest)) => return feed_event(id, &link, &evidence, manifest),
                Ok(Scan::Asset(inspection)) => {
                    evidence = inspection;
                    inspected_route(evidence.representation)
                }
                scan => {
                    match scrape::discover(&link.url, &config, scan) {
                        Ok(page) => return Event::PageResolved(id, Ok(page)),
                        Err(error) => discovery_error = Some(error),
                    }
                    Route::Inspect
                }
            };
        }
    }
    if route == Route::Hls
        && config.cookie_browser == "不使用"
        && let Ok(result) = hls::probe(&link, &config)
    {
        return Event::Resolved(id, Ok(result));
    }
    if route == Route::Dash
        && config.cookie_browser == "不使用"
        && let Ok(result) = dash::probe(&link, &config)
    {
        return Event::Resolved(id, Ok(result));
    }
    if route == Route::DirectMp4
        && config.cookie_browser == "不使用"
        && let Ok(result) = progressive::probe(
            &ytdlp.with_file_name("ffprobe.exe"),
            &link,
            &config,
            &evidence,
        )
    {
        return Event::Resolved(id, Ok(result));
    }
    if route == Route::DirectMatroska
        && config.cookie_browser == "不使用"
        && let Some(result) = web_video::probe(&link, &config, &mut evidence)
    {
        return Event::Resolved(id, Ok(result));
    }
    if (route == Route::DirectAudio || (route == Route::DirectMp4 && evidence.prefix_checked))
        && config.cookie_browser == "不使用"
        && let Ok(result) = audio::probe(
            &ytdlp.with_file_name("ffprobe.exe"),
            &link,
            &config,
            &evidence,
        )
    {
        return Event::Resolved(id, Ok(result));
    }
    match route {
        Route::XVideo => {
            if !runtime::available(&ytdlp) {
                return Event::Resolved(
                    id,
                    Err("视频解析组件缺失，可通过顶部的「安装」补齐".to_owned()),
                );
            }
            let result = media::probe(&ytdlp, &link.url, &config, None);
            match result {
                Ok(video) if collect_page && link.page_resource.is_none() => {
                    let extras = discover(&link, &config).unwrap_or_default();
                    Event::PageResolved(id, Ok(video_manifest(&link, video.title, extras)))
                }
                Ok(video) => Event::Resolved(id, Ok(video)),
                Err(error) => Event::Resolved(id, Err(x_video_error(error, &config))),
            }
        }
        Route::XProfile => {
            Event::PageResolved(id, crate::x_profile::discover(&link.url, &config, &ytdlp))
        }
        Route::File => file_event(id, &link, &evidence),
        Route::Torrent => {
            let result = (|| {
                if !link.magnet() && link.torrent_file.is_none() {
                    link.torrent_file = Some(http_asset::torrent_file(&link, &config)?);
                }
                bt::probe(&link, &config)
            })();
            Event::TorrentResolved(id, result.map_err(friendly))
        }
        Route::MagnetSearch => {
            Event::PageResolved(id, crate::magnet_search::discover(&link.url, &config))
        }
        Route::Pixiv => Event::PageResolved(id, crate::pixiv::discover(&link.url, &config)),
        Route::Feed => match static_page::scan(&link, &config) {
            Ok(Scan::Feed(manifest)) => feed_event(id, &link, &evidence, manifest),
            Ok(Scan::Asset(inspection)) if inspection.representation == Representation::File => {
                file_event(id, &link, &inspection)
            }
            Ok(_) => Event::PageResolved(id, Err("订阅返回了未识别的内容".to_owned())),
            Err(error) => Event::PageResolved(id, Err(error)),
        },
        Route::Media
        | Route::DirectMp4
        | Route::DirectMatroska
        | Route::DirectAudio
        | Route::Hls
        | Route::Dash
        | Route::Inspect => {
            let referer = link.page_resource.as_ref().map(|r| r.referer.as_str());
            let result = if let Some(id) = gallery::note_ref(&config, &link.url) {
                gallery::note_probe(&id, &config)
            } else if runtime::available(&ytdlp) {
                media::probe(&ytdlp, &link.url, &config, referer)
            } else {
                Err("视频解析组件缺失，可通过顶部的「安装」补齐".to_owned())
            };
            match result {
                Ok(media)
                    if collect_page
                        && route == Route::Media
                        && link.page_resource.is_none()
                        && media.images.is_empty()
                        && url::Url::parse(&link.url)
                            .is_ok_and(|u| routing::kind(&u).is_none()) =>
                {
                    if let Ok(page) = discover(&link, &config) {
                        if !media.levels.is_empty() {
                            return Event::PageResolved(
                                id,
                                Ok(video_manifest(&link, media.title, page)),
                            );
                        }
                        if page
                            .resources
                            .iter()
                            .any(|r| matches!(r.kind.as_str(), "audio" | "video"))
                        {
                            return Event::PageResolved(id, Ok(page));
                        }
                    }
                    Event::Resolved(id, Ok(media))
                }
                Ok(result) => Event::Resolved(id, Ok(result)),
                Err(error) if let Some(issue) = SessionIssue::from_error(&error) => {
                    Event::Resolved(id, Err(issue.message(&config.cookie_browser)))
                }
                Err(_) if evidence.fallback_file => file_event(id, &link, &evidence),
                Err(error) if !collect_page => Event::Resolved(id, Err(friendly(error))),
                Err(error) => match discovery_error.map_or_else(|| discover(&link, &config), Err) {
                    Ok(result) => Event::PageResolved(id, Ok(result)),
                    Err(scrape_error) => Event::Resolved(
                        id,
                        Err(format!("{}\n网页抓取：{scrape_error}", friendly(error))),
                    ),
                },
            }
        }
        Route::Unsupported => Event::Resolved(id, Err("暂不支持此链接协议".to_owned())),
    }
}

fn x_video_error(error: String, config: &Config) -> String {
    if let Some(issue) = SessionIssue::from_error(&error) {
        return issue.message(&config.cookie_browser);
    }
    let detail = friendly(error);
    let message = detail.to_ascii_lowercase();
    if ![
        "unavailable",
        "no video",
        "not a video",
        "log in",
        "login",
        "not available",
        "可播放格式",
    ]
    .iter()
    .any(|part| message.contains(part))
    {
        return format!("解析 X 视频失败。\n{detail}");
    }
    let hint = if config.cookie_browser == "不使用" {
        "若这条帖子需要登录，请先在浏览器中确认能播放，再到「设置 → 网络 → 浏览器登录状态」选中该浏览器，保存后重新解析。"
    } else {
        "请确认所选浏览器中的账号可以播放这条视频，再重新解析。"
    };
    format!("未能获取链接指定的 X 视频。{hint}\n{detail}")
}

fn video_manifest(link: &Link, title: String, mut page: PageManifest) -> PageManifest {
    page.resources.retain(|item| item.url != link.url);
    if page.resources.len() >= static_page::MAX_RESOURCES {
        page.resources.truncate(static_page::MAX_RESOURCES - 1);
        page.truncated = true;
    }
    page.resources.insert(
        0,
        PageResource {
            category: Some(Category::Video),
            url: link.url.clone(),
            name: title.clone(),
            kind: "video".into(),
            referer: link.url.clone(),
            selected: true,
        },
    );
    page.title = title;
    page.focus = Focus::Resource(link.url.clone());
    page
}

fn inspected_route(representation: Representation) -> Route {
    match representation {
        Representation::File => Route::File,
        Representation::Torrent => Route::Torrent,
        Representation::Hls => Route::Hls,
        Representation::Dash => Route::Dash,
        Representation::Feed => Route::Feed,
        Representation::DirectMp4 => Route::DirectMp4,
        Representation::DirectMatroska => Route::DirectMatroska,
        Representation::DirectAudio => Route::DirectAudio,
        Representation::Media => Route::Media,
        Representation::Unknown => Route::Inspect,
    }
}

fn file_event(id: String, link: &Link, evidence: &http_asset::Inspection) -> Event {
    Event::FileResolved(id, http_asset::resource(link, evidence), evidence.file)
}

fn feed_event(
    id: String,
    link: &Link,
    evidence: &http_asset::Inspection,
    manifest: crate::model::PageManifest,
) -> Event {
    if manifest.resources.is_empty() {
        file_event(id, link, evidence)
    } else {
        Event::PageResolved(id, Ok(manifest))
    }
}

fn discover(link: &Link, config: &Config) -> Result<crate::model::PageManifest, String> {
    scrape::discover(&link.url, config, static_page::scan(link, config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };

    #[test]
    fn numbered_x_video_is_recognized_before_other_media() {
        let mut link = Link::new("https://x.com/example/status/123/video/2?s=20".into(), 0);
        assert_eq!(routing::classify(&link), Route::XVideo);
        for url in [
            "https://mobile.twitter.com/i/web/status/123/video/2/",
            "https://x.com/statuses/123/video/1",
        ] {
            link.url = url.into();
            assert_eq!(routing::classify(&link), Route::XVideo);
        }
        for url in [
            "https://x.com/example/status/123",
            "https://x.com/example/status/123/photo/2",
            "https://x.com/example/status/123/video/0",
            "https://x.com.example.org/example/status/123/video/2",
        ] {
            link.url = url.into();
            assert_ne!(routing::classify(&link), Route::XVideo);
        }
    }

    #[test]
    fn webpage_mode_selects_only_the_verified_x_video() {
        let link = Link::new("https://x.com/example/status/123/video/2".into(), 0);
        let url = url::Url::parse(&link.url).unwrap();
        let extras = static_page::extract(
            &url,
            "<img src='/avatar.jpg'><video src='/sidebar.mp4'></video>",
        );
        let mut page = video_manifest(&link, "指定视频".into(), extras);
        page.prepare_choices();
        assert_eq!(page.resources.len(), 3);
        assert_eq!(page.primary_count, 1);
        assert_eq!(page.take_selected()[0].url, link.url);
        assert!(page.take_selected().is_empty());
    }

    #[test]
    #[ignore = "requires a live X post and a local extractor"]
    fn live_x_video() {
        let url = std::env::var("JIUDOWN_X_VIDEO_URL").unwrap();
        let ytdlp = PathBuf::from(std::env::var_os("JIUDOWN_X_EXTRACTOR").unwrap());
        let unavailable = std::env::var_os("JIUDOWN_X_UNAVAILABLE").is_some();
        let fixture_lock = std::env::var_os("JIUDOWN_X_FIXTURE_LOCK").is_some();
        let mut config = Config::default();
        if fixture_lock {
            // The fixture executable simulates the database error. This identifier
            // cannot select a real browser if the wrong executable is supplied.
            config.cookie_browser = "jiudown-test-fixture".into();
        }
        let link = Link::new(url.clone(), 0);
        for web in [false, true] {
            config.web_scraping.enabled = web;
            let event = resolve(Request {
                link: link.clone(),
                config: config.clone(),
                ytdlp: ytdlp.clone(),
            });
            match event {
                Event::Resolved(_, Err(e)) if unavailable => {
                    let expected = if fixture_lock {
                        "占用数据文件"
                    } else {
                        "浏览器登录状态"
                    };
                    assert!(e.contains(expected), "{e}");
                    println!("X_UNAVAILABLE web={web}");
                }
                Event::Resolved(_, Ok(video)) if !unavailable && !web => {
                    assert!(video.images.is_empty() && !video.levels.is_empty());
                    if fixture_lock {
                        assert_eq!(
                            video.media_backend,
                            crate::model::MediaBackend::PublicCompatibility
                        );
                    }
                    println!(
                        "X_LEVELS {:?}",
                        video.levels.iter().map(|l| &l.label).collect::<Vec<_>>()
                    );
                    if std::env::var_os("JIUDOWN_X_DOWNLOAD").is_some() {
                        let temp = tempfile::tempdir().unwrap();
                        let config = Config {
                            download_dir: temp.path().display().to_string(),
                            ..config.clone()
                        };
                        let mut selected = link.clone();
                        selected.media_backend = video.media_backend;
                        selected.levels = video.levels;
                        selected.quality_index = selected.levels.len() - 1;
                        let (tx, _rx) = mpsc::channel();
                        let path = media::download(
                            &selected.id,
                            &ytdlp,
                            &ytdlp.with_file_name("ffmpeg.exe"),
                            &config,
                            &selected,
                            &tx,
                        )
                        .unwrap();
                        assert!(path.is_file());
                        let probe = crate::process::command(&ytdlp.with_file_name("ffprobe.exe"))
                            .args([
                                "-v",
                                "error",
                                "-select_streams",
                                "v:0",
                                "-show_entries",
                                "stream=height",
                                "-of",
                                "csv=p=0",
                            ])
                            .arg(path)
                            .output()
                            .unwrap();
                        assert!(probe.status.success());
                        let height = String::from_utf8(probe.stdout)
                            .unwrap()
                            .trim()
                            .parse::<u32>()
                            .unwrap();
                        assert_eq!(height, selected.levels[selected.quality_index].height);
                        println!("X_DOWNLOAD verified video height {height}");
                    }
                }
                Event::PageResolved(_, Ok(mut page)) if !unavailable && web => {
                    page.prepare_choices();
                    assert_eq!(page.primary_count, 1);
                    assert_eq!(page.take_selected()[0].url, url);
                    println!("X_PAGE confirmed selected video");
                }
                Event::Resolved(_, Err(e)) | Event::PageResolved(_, Err(e)) => panic!("{e}"),
                _ => panic!("wrong result for {url}, web={web}"),
            }
        }
    }

    #[test]
    #[ignore = "requires local browser and HTTP fixture serving static and script-generated links"]
    fn web_scraping_preferences_fixture() {
        let origin = std::env::var("JIUDOWN_WEB_FIXTURE").unwrap();
        let run = |path: &str, config: &Config| {
            resolve(Request {
                link: Link::new(format!("{origin}/{path}"), 0),
                config: config.clone(),
                ytdlp: PathBuf::new(),
            })
        };
        let mut config = Config::default();
        assert!(matches!(run("off", &config), Event::Resolved(_, Err(_))));
        assert!(matches!(
            run("static.pdf", &config),
            Event::FileResolved(..)
        ));
        config.web_scraping.enabled = true;
        config.web_scraping.dynamic = true;
        for path in ["mixed", "scripts-only"] {
            let Event::PageResolved(_, Ok(page)) = run(path, &config) else {
                panic!("missing rendered {path}")
            };
            assert!(
                page.resources
                    .iter()
                    .any(|r| r.url.ends_with("/dynamic.pdf"))
            );
        }
        config.web_scraping.dynamic = false;
        let Event::PageResolved(_, Ok(page)) = run("mixed", &config) else {
            panic!("missing static page")
        };
        assert!(
            page.resources
                .iter()
                .any(|r| r.url.ends_with("/static.pdf"))
        );
        assert!(
            !page
                .resources
                .iter()
                .any(|r| r.url.ends_with("/dynamic.pdf"))
        );
        config.web_scraping.enabled = false;
        config.web_scraping.dynamic = true;
        assert!(matches!(
            run("master-off", &config),
            Event::Resolved(_, Err(_))
        ));
    }

    #[test]
    fn resolves_redirected_feed_without_fetching_enclosures() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let body = r#"<?xml version="1.0"?>
<rss version="2.0">
  <channel xml:base="assets/"><title>Podcast</title>
    <item xml:base="season/"><title>Episode &amp; notes</title>
      <enclosure url="edge?sig=x&amp;expires=5" type="audio/mpeg" />
      <enclosure url="edge?sig=x&amp;expires=5#copy" />
      <enclosure url="file:///private" />
      <link>https://example.org/article</link>
    </item>
  </channel>
</rss>"#;
        let expected = [
            ("HEAD", "/start"),
            ("HEAD", "/feeds/podcast"),
            ("GET", "/start"),
            ("GET", "/feeds/podcast"),
        ];
        let server = thread::spawn(move || {
            for (method, path) in expected {
                let (mut connection, _) = server.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut headers = BufReader::new(&connection);
                let mut line = String::new();
                headers.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), format!("{method} {path} HTTP/1.1"));
                for header in headers.lines() {
                    let header = header.unwrap();
                    if header.is_empty() {
                        break;
                    }
                    assert!(!header.to_ascii_lowercase().starts_with("range:"));
                }
                if path == "/start" {
                    connection.write_all(b"HTTP/1.1 302 Found\r\nLocation: /feeds/podcast\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    continue;
                }
                write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                if method == "GET" {
                    connection.write_all(body.as_bytes()).unwrap();
                }
            }
        });
        let (tx, rx) = mpsc::channel();
        let resolver = start(tx);
        resolver
            .send(Request {
                link: Link::new(format!("{origin}/start"), 0),
                config: Config {
                    scrape_with_scrapling: true,
                    ..Config::default()
                },
                ytdlp: PathBuf::new(),
            })
            .ok()
            .unwrap();
        let Event::PageResolved(_, Ok(manifest)) = rx.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected feed attachments");
        };
        assert_eq!(manifest.title, "Podcast");
        let [resource] = manifest.resources.as_slice() else {
            panic!("expected one deduplicated attachment");
        };
        assert_eq!(resource.name, "Episode & notes");
        assert_eq!(
            resource.url,
            format!("{origin}/feeds/assets/season/edge?sig=x&expires=5")
        );
        assert_eq!(resource.referer, format!("{origin}/feeds/podcast"));
        assert_eq!(resource.kind, "audio");
        assert!(resource.selected);
        server.join().unwrap();
    }

    #[test]
    fn routes_extensionless_file_through_range_fallback_without_external_helpers() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/signed?token=123", server.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut head, _) = server.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&head).read_line(&mut line).unwrap();
            assert!(line.starts_with("HEAD /signed?token=123 "));
            head.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let (mut get, _) = server.accept().unwrap();
            let mut request = BufReader::new(&get).lines();
            assert!(
                request
                    .next()
                    .unwrap()
                    .unwrap()
                    .starts_with("GET /signed?token=123 ")
            );
            assert!(
                request
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .any(|line| line.eq_ignore_ascii_case("range: bytes=0-16383"))
            );
            get.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Type: application/pdf\r\nContent-Length: 1\r\nContent-Range: bytes 0-0/1200\r\nConnection: close\r\n\r\nx").unwrap();
        });
        let (tx, rx) = mpsc::channel();
        let resolver = start(tx);
        let link = Link::new(url.clone(), 0);
        let id = link.id.clone();
        assert!(
            resolver
                .send(Request {
                    link,
                    ytdlp: PathBuf::new(),
                    config: Config::default(),
                })
                .is_ok()
        );
        let event = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let Event::FileResolved(resolved_id, resource, None) = event else {
            panic!("expected native file route")
        };
        assert_eq!(resolved_id, id);
        assert_eq!(resource.url, url);
        assert_eq!(resource.kind, "file");
        server.join().unwrap();
    }

    #[test]
    #[ignore = "run tools/verify_sniff.py with local HTTP responses"]
    fn file_signature_fixture() {
        use crate::model::{MediaBackend, PageResource};

        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = env("JIUDOWN_SNIFF_URL");
        let mut link = Link::new(url.clone(), 0);
        link.page_resource = Some(PageResource {
            category: None,
            url,
            name: "fixture".to_owned(),
            kind: "unknown".to_owned(),
            referer: env("JIUDOWN_SNIFF_REFERER"),
            selected: true,
        });
        let mut config = Config {
            download_dir: env("JIUDOWN_SNIFF_OUT"),
            ..Config::default()
        };
        let expected = env("JIUDOWN_SNIFF_EXPECT");
        config.web_scraping.enabled = expected == "page";
        if expected == "torrent" {
            assert_eq!(
                http_asset::inspect(&link, &config).unwrap().representation,
                Representation::Torrent
            );
            return;
        }
        let result = resolve(Request {
            link: link.clone(),
            config: config.clone(),
            ytdlp: PathBuf::from(env("JIUDOWN_SNIFF_YTDLP")),
        });
        match result {
            Event::FileResolved(id, resource, file)
                if matches!(&*expected, "download" | "changed") =>
            {
                assert_eq!(id, link.id);
                assert_eq!(resource.kind, env("JIUDOWN_SNIFF_KIND"));
                link.page_resource = Some(resource);
                link.detected_file = file;
                let (tx, _rx) = mpsc::channel();
                let result = http_asset::download("fixture", &link, &config, &tx);
                if expected == "changed" {
                    assert!(result.unwrap_err().contains("文件类型已变化"));
                    assert!(
                        std::fs::read_dir(PathBuf::from(config.download_dir).join("网页资源"))
                            .unwrap()
                            .next()
                            .is_none()
                    );
                } else {
                    println!("JIUDOWN_OUTPUT {}", result.unwrap().display());
                }
            }
            Event::PageResolved(id, result) if expected == "page" => {
                assert_eq!(id, link.id);
                let manifest = result.unwrap();
                assert!(
                    manifest
                        .resources
                        .iter()
                        .any(|resource| resource.url.ends_with("/linked.pdf"))
                );
            }
            Event::Resolved(id, result) => {
                assert_eq!(id, link.id);
                let result = result.unwrap();
                match expected.as_str() {
                    "hls" => assert_eq!(result.media_backend, MediaBackend::Hls),
                    "dash" => assert_eq!(result.media_backend, MediaBackend::Dash),
                    "mp4" => assert_eq!(result.media_backend, MediaBackend::DirectMp4),
                    "audio" => assert!(
                        matches!(result.media_backend, MediaBackend::DirectAudio(source) if source.channels == 2)
                    ),
                    _ => panic!("unexpected media result"),
                }
            }
            _ => panic!("unexpected resource result: {expected}"),
        }
    }
}
