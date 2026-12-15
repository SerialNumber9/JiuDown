use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use crate::{bt, paths, scrape};

use serde_json::Value;

use crate::model::{Config, Level, Link, MAX_COMPONENT_BYTES, Task};

const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const FFMPEG_URL: &str = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl-shared.zip";
const BOT_UA: &str = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

pub enum Event {
    PageResolved(String, Result<crate::model::PageManifest, String>),
    TorrentResolved(
        String,
        Result<(String, crate::model::TorrentManifest), String>,
    ),
    Resolved(String, Result<Resolved, String>),
    Progress(String, TaskPatch),
    Installed(Result<(), String>),
}

#[derive(Clone)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub state: Option<crate::model::State>,
    pub progress: Option<f32>,
    pub speed: Option<String>,
    pub size: Option<String>,
    pub error: Option<String>,
    pub output: Option<String>,
}

#[derive(Clone)]
pub struct Resolved {
    pub title: String,
    pub levels: Vec<Level>,
    pub images: Vec<Vec<String>>,
}

pub struct Core {
    tx: Sender<Event>,
    pub config: Config,
}

impl Core {
    pub fn new(tx: Sender<Event>, config: Config) -> Self {
        Self { tx, config }
    }

    pub fn root(&self) -> PathBuf {
        paths::root()
    }

    pub fn ytdlp(&self) -> PathBuf {
        paths::bin().join("yt-dlp.exe")
    }

    pub fn ffmpeg(&self) -> PathBuf {
        paths::bin().join("ffmpeg.exe")
    }

    pub fn core_available(&self) -> bool {
        self.ytdlp().is_file() && self.ffmpeg().is_file()
    }

    pub fn save(&self) {
        let data = paths::data();
        let _ = fs::create_dir_all(&data);
        if let Ok(text) = serde_json::to_string_pretty(&self.config) {
            let _ = fs::write(data.join("config.json"), text);
        }
    }

    pub fn resolve(&self, link: &Link) {
        if link.torrent() {
            let sender = self.tx.clone();
            let id = link.id.clone();
            let mut link = link.clone();
            let config = self.config.clone();
            thread::spawn(move || {
                let result = (|| {
                    if !link.magnet() && link.torrent_file.is_none() {
                        link.torrent_file = Some(scrape::torrent_file(&link, &config)?);
                    }
                    bt::probe(&link, &config)
                })()
                .map_err(friendly);
                let _ = sender.send(Event::TorrentResolved(id, result));
            });
            return;
        }
        if link.scrape_page {
            let (tx, link, config) = (self.tx.clone(), link.clone(), self.config.clone());
            thread::spawn(move || {
                let _ = tx.send(Event::PageResolved(
                    link.id,
                    scrape::probe(&link.url, &config),
                ));
            });
            return;
        }
        if link.direct_resource() {
            let _ = self.tx.send(Event::Resolved(
                link.id.clone(),
                Ok(Resolved {
                    title: link
                        .page_resource
                        .as_ref()
                        .map(|resource| resource.name.clone())
                        .unwrap_or_else(|| link.url.clone()),
                    levels: Vec::new(),
                    images: Vec::new(),
                }),
            ));
            return;
        }
        if let Err(error) = crate::runtime::ensure("media") {
            let _ = self.tx.send(Event::Resolved(link.id.clone(), Err(error)));
            return;
        }
        if !self.core_available() {
            let _ = self.tx.send(Event::Resolved(
                link.id.clone(),
                Err("视频下载核心尚未就绪，安装后可重新解析".to_owned()),
            ));
            return;
        }
        let (id, url, exe, config) = (
            link.id.clone(),
            link.url.clone(),
            self.ytdlp(),
            self.config.clone(),
        );
        let tx = self.tx.clone();
        let referer = link
            .page_resource
            .as_ref()
            .map(|resource| resource.referer.clone());
        thread::spawn(move || {
            let result = if let Some(aweme_id) = note_ref(&config, &url) {
                note_probe(&aweme_id, &config)
            } else {
                probe(&exe, &url, &config, referer.as_deref())
            };
            match result {
                Ok(resolved) => {
                    let _ = tx.send(Event::Resolved(id, Ok(resolved)));
                }
                Err(error) => match scrape::probe(&url, &config) {
                    Ok(page) => {
                        let _ = tx.send(Event::PageResolved(id, Ok(page)));
                    }
                    Err(scrape_error) => {
                        let _ = tx.send(Event::Resolved(
                            id,
                            Err(format!("{}\n网页抓取：{scrape_error}", friendly(error))),
                        ));
                    }
                },
            }
        });
    }

    pub fn install(&self) {
        let (tx, config, root) = (self.tx.clone(), self.config.clone(), paths::root());
        thread::spawn(move || {
            let result = install_components(&root, &config);
            let _ = tx.send(Event::Installed(result.map_err(friendly)));
        });
    }

    pub fn start(&self, task: &Task) {
        let (id, exe, ffmpeg, config, link) = (
            task.id.clone(),
            self.ytdlp(),
            self.ffmpeg(),
            self.config.clone(),
            task.link.clone(),
        );
        let tx = self.tx.clone();
        thread::spawn(move || {
            let _ = tx.send(Event::Progress(
                id.clone(),
                TaskPatch {
                    state: Some(crate::model::State::Working),
                    ..empty_patch()
                },
            ));
            let result = if link.torrent() {
                bt::download(&link, &config, |patch| {
                    let _ = tx.send(Event::Progress(id.clone(), patch));
                })
            } else if link.direct_resource() {
                scrape::download(&id, &link, &config, &tx)
            } else if link.gallery() {
                download_note(&id, &config, &link, &tx)
            } else {
                crate::runtime::ensure("media")
                    .and_then(|_| download(&id, &exe, &ffmpeg, &config, &link, &tx))
            };
            let patch = match result {
                Ok(output) => TaskPatch {
                    state: Some(crate::model::State::Done),
                    progress: Some(1.0),
                    output: Some(output.to_string_lossy().into_owned()),
                    ..empty_patch()
                },
                Err(error) => TaskPatch {
                    state: Some(crate::model::State::Failed),
                    error: Some(friendly(error)),
                    ..empty_patch()
                },
            };
            let _ = tx.send(Event::Progress(id, patch));
        });
    }
}

pub fn empty_patch() -> TaskPatch {
    TaskPatch {
        title: None,
        state: None,
        progress: None,
        speed: None,
        size: None,
        error: None,
        output: None,
    }
}

pub fn fetch_text(url: &str, config: &Config) -> Result<String, String> {
    client(config, true)?
        .get(url)
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .text()
        .map_err(|error| error.to_string())
}

fn client(config: &Config, redirects: bool) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .redirect(if redirects {
            reqwest::redirect::Policy::limited(10)
        } else {
            reqwest::redirect::Policy::none()
        })
        .user_agent(BOT_UA)
        .cookie_store(true);
    if config.proxy.is_empty() {
        builder = builder.no_proxy();
    } else {
        builder =
            builder.proxy(reqwest::Proxy::all(&config.proxy).map_err(|error| error.to_string())?);
    }
    builder.build().map_err(|error| error.to_string())
}

pub(crate) fn worker_command(exe: &Path) -> Command {
    let command = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    command
}

fn root_command(exe: &Path, config: &Config, url: &str) -> Command {
    let mut command = worker_command(exe);
    command.arg("--no-warnings");
    if !config.proxy.is_empty() {
        command.arg("--proxy").arg(&config.proxy);
    }
    if config.cookie_browser != "不使用" {
        command
            .arg("--cookies-from-browser")
            .arg(&config.cookie_browser);
    }
    command
        .arg("--playlist-end")
        .arg(config.playlist_limit.to_string());
    command.arg(url);
    command
}

fn probe(
    exe: &Path,
    url: &str,
    config: &Config,
    referer: Option<&str>,
) -> Result<Resolved, String> {
    let mut command = root_command(exe, config, url);
    if let Some(referer) = referer {
        command.args(["--referer", referer]);
    }
    let output = command
        .args([
            "--socket-timeout",
            "15",
            "--retries",
            "1",
            "--extractor-retries",
            "1",
        ])
        .args(["--dump-single-json", "--skip-download"])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let info: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let empty = Vec::new();
    let mut levels: Vec<Level> = info["formats"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|format| format["vcodec"].as_str().unwrap_or("none") != "none")
        .filter_map(|format| {
            let height = format["height"].as_u64().unwrap_or(0) as u32;
            if height == 0 {
                return None;
            }
            let fps = format["fps"].as_f64().unwrap_or(0.0);
            let label = format!("{}P{}", height, if fps >= 50.0 { " 高帧率" } else { "" });
            Some(Level {
                label,
                selector: format["format_id"].as_str().unwrap_or("").to_owned(),
                height,
            })
        })
        .collect();
    levels.sort_by(|left, right| right.height.cmp(&left.height));
    levels.dedup_by(|left, right| left.label == right.label);
    let images = gallery_entries(info["entries"].as_array().unwrap_or(&empty));
    Ok(Resolved {
        title: info["title"].as_str().unwrap_or(url).to_owned(),
        levels,
        images,
    })
}

fn gallery_entries(entries: &[Value]) -> Vec<Vec<String>> {
    if entries.is_empty() {
        return Vec::new();
    }
    let mut images = Vec::new();
    for entry in entries {
        let mut candidates: Vec<String> = entry["url"]
            .as_str()
            .filter(|url| is_image_url(url))
            .map(str::to_owned)
            .into_iter()
            .collect();
        if let Some(formats) = entry["formats"].as_array() {
            for format in formats {
                if let Some(url) = format["url"].as_str().filter(|url| is_image_url(url)) {
                    push_unique(&mut candidates, url.to_owned());
                }
            }
        }
        if !candidates.is_empty() {
            images.push(candidates);
        }
    }
    if images.len() > 1 { images } else { Vec::new() }
}

fn is_image_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["image/", ".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif"]
        .iter()
        .any(|marker| lower.contains(marker))
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

fn pure_note_id(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    for kind in ["note", "slides"] {
        let needle = format!("/{kind}/");
        if let Some((_, rest)) = lower.split_once(&needle) {
            let id = rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>();
            if id.len() >= 6 {
                return Some(id);
            }
        }
    }
    None
}

fn note_ref(config: &Config, url: &str) -> Option<String> {
    if let Some(id) = pure_note_id(url) {
        return Some(id);
    }
    let lower = url.to_ascii_lowercase();
    if !lower.contains("douyin.com") && !lower.contains("iesdouyin.com") {
        return None;
    }
    let http = client(config, false).ok()?;
    let mut location = url.to_owned();
    for _ in 0..3 {
        let response = http
            .get(&location)
            .header("User-Agent", MOBILE_UA)
            .send()
            .ok()?;
        let next = response
            .headers()
            .get(reqwest::header::LOCATION)?
            .to_str()
            .ok()?;
        let next = url::Url::parse(&location)
            .ok()?
            .join(next)
            .ok()?
            .to_string();
        if let Some(id) = pure_note_id(&next) {
            return Some(id);
        }
        location = next;
    }
    None
}

fn note_page(
    http: &reqwest::blocking::Client,
    aweme_id: &str,
    mobile: bool,
) -> Result<String, String> {
    if mobile {
        let _ = http
            .get("https://www.iesdouyin.com/")
            .header("User-Agent", MOBILE_UA)
            .send();
    }
    http.get(format!("https://www.iesdouyin.com/share/note/{aweme_id}/"))
        .header("User-Agent", if mobile { MOBILE_UA } else { BOT_UA })
        .header("Referer", "https://www.douyin.com/")
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .text()
        .map_err(|error| error.to_string())
}

fn note_probe(aweme_id: &str, config: &Config) -> Result<Resolved, String> {
    let http = client(config, true)?;
    let mut images: Vec<Vec<String>> = Vec::new();
    let mut title = String::new();
    for mobile in [true, false] {
        let Ok(html) = note_page(&http, aweme_id, mobile) else {
            continue;
        };
        if mobile {
            if let Some(data) = router_data(&html) {
                if let Some(item) = router_item(&data) {
                    if title.is_empty() {
                        title = item["desc"].as_str().unwrap_or("").trim().to_owned();
                    }
                    if let Some(list) = item["images"].as_array() {
                        for (index, entry) in list.iter().enumerate() {
                            let mut candidates = Vec::new();
                            for field in ["url_list", "download_url_list"] {
                                if let Some(urls) = entry[field].as_array() {
                                    for value in urls.iter().filter_map(Value::as_str) {
                                        push_unique(&mut candidates, value.to_owned());
                                    }
                                }
                            }
                            candidates
                                .sort_by_key(|value| !value.to_ascii_lowercase().contains(".jpeg"));
                            if index >= images.len() {
                                images.push(candidates);
                            } else {
                                for candidate in candidates {
                                    push_unique(&mut images[index], candidate);
                                }
                            }
                        }
                    }
                }
            }
        } else {
            for block in script_blocks(&html, "application/ld+json") {
                let Ok(data) = serde_json::from_str::<Value>(&html_unescape(&block)) else {
                    continue;
                };
                let Some(list) = data["image"].as_array() else {
                    continue;
                };
                let urls: Vec<String> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if urls.is_empty() {
                    continue;
                }
                if title.is_empty() {
                    title = data["headline"].as_str().unwrap_or("").trim().to_owned();
                }
                for (index, candidate) in urls.into_iter().enumerate() {
                    if index >= images.len() {
                        images.push(vec![candidate]);
                    } else {
                        push_unique(&mut images[index], candidate);
                    }
                }
            }
        }
    }
    images.retain(|group| !group.is_empty());
    if images.is_empty() {
        return Err("没有取到图集，稍后重试".to_owned());
    }
    Ok(Resolved {
        title: if title.is_empty() {
            "图集".to_owned()
        } else {
            title
        },
        levels: vec![Level {
            label: "原图".to_owned(),
            selector: String::new(),
            height: 0,
        }],
        images,
    })
}

fn router_data(html: &str) -> Option<Value> {
    let start = html.find("_ROUTER_DATA")?;
    let brace = html[start..].find('{')? + start;
    let end = html[brace..].find("</script>")? + brace;
    let text = html[brace..end].trim().trim_end_matches(';').trim();
    serde_json::from_str(text).ok()
}

fn router_item(data: &Value) -> Option<&Value> {
    data["loaderData"]
        .as_object()?
        .values()
        .find_map(|page| page["videoInfoRes"]["item_list"].as_array())
        .and_then(|items| items.first())
}

fn script_blocks(html: &str, marker: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut rest = html;
    loop {
        let Some(start) = rest.find(marker) else {
            break;
        };
        let Some(open) = rest[start..].find('>').map(|offset| start + offset + 1) else {
            break;
        };
        let Some(close) = rest[open..].find("</script>").map(|offset| open + offset) else {
            break;
        };
        blocks.push(rest[open..close].to_owned());
        rest = &rest[close + 9..];
    }
    blocks
}

fn html_unescape(text: &str) -> String {
    text.replace("\\u002F", "/")
        .replace("\\/", "/")
        .replace("&quot;", "\"")
}

fn download(
    id: &str,
    exe: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let out_dir = PathBuf::from(&config.download_dir);
    fs::create_dir_all(&out_dir).map_err(|error| error.to_string())?;
    let direct = matches!(link.format(), "mp4" | "mp3");
    // Media discovered on a page may require that page as its Referer.
    let template = out_dir.join("%(title).120B)s.%(ext)s");
    let mut command = worker_command(exe);
    if let Some(resource) = &link.page_resource {
        command.args(["--referer", &resource.referer]);
    }
    command
        .arg("--no-warnings")
        .arg("--newline")
        .arg("--progress")
        .arg("--continue")
        .arg("--retries")
        .arg("3")
        .arg("--ffmpeg-location")
        .arg(ffmpeg)
        .arg("-f")
        .arg(link.selector())
        .arg("-o")
        .arg(&template);
    if link.format() == "mp4" {
        command.arg("--merge-output-format").arg("mp4");
    }
    if !config.proxy.is_empty() {
        command.arg("--proxy").arg(&config.proxy);
    }
    if config.cookie_browser != "不使用" {
        command
            .arg("--cookies-from-browser")
            .arg(&config.cookie_browser);
    }
    if config.speed_limit > 0 {
        command
            .arg("--limit-rate")
            .arg(format!("{}K", config.speed_limit));
    }
    command
        .arg("--playlist-end")
        .arg(config.playlist_limit.to_string());
    if link.audio() {
        if direct {
            command.args(["-x", "--audio-format", link.format()]);
            if link.channel_index == 0 {
                command.args(["--postprocessor-args", "-ac 1"]);
            }
        }
    }
    command
        .arg("--print")
        .arg("after_move:filepath")
        .arg(&link.url);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("stdout")?;
    let stderr = child.stderr.take().ok_or("stderr")?;
    let (line_tx, line_rx) = mpsc::channel();
    let stdout_tx = line_tx.clone();
    thread::spawn(move || stream_lines(stdout, stdout_tx));
    thread::spawn(move || stream_lines(stderr, line_tx));
    let mut output = String::new();
    let mut error_detail = String::new();
    loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => {
                let _ = child.wait();
                for line in line_rx.try_iter() {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
                for line in line_rx.iter() {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
                if !status.success() {
                    return Err(if error_detail.is_empty() {
                        format!("下载失败（{}）", status)
                    } else {
                        error_detail
                    });
                }
                break;
            }
            None => {
                if let Ok(line) = line_rx.recv_timeout(Duration::from_millis(30)) {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
            }
        }
    }
    let final_path = if output.is_empty() {
        out_dir
    } else {
        PathBuf::from(output)
    };
    if direct {
        return Ok(final_path);
    }
    convert_output(&final_path, ffmpeg, link, id, tx)
}

fn convert_output(
    source: &Path,
    ffmpeg: &Path,
    link: &Link,
    id: &str,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let candidates: Vec<PathBuf> = if source.is_dir() {
        fs::read_dir(source)
            .map_err(|error| error.to_string())?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.is_file())
            .collect()
    } else {
        vec![source.to_path_buf()]
    };
    let Some(input) = candidates
        .iter()
        .max_by_key(|path| path.metadata().map(|metadata| metadata.len()).unwrap_or(0))
    else {
        return Err("没有可转换的文件".to_owned());
    };
    let target = input.with_extension(link.format());
    if target == *input {
        return Ok(target);
    }
    let _ = tx.send(Event::Progress(
        id.to_owned(),
        TaskPatch {
            progress: Some(0.0),
            ..empty_patch()
        },
    ));
    let mut command = worker_command(ffmpeg);
    command.arg("-y").arg("-i").arg(input);
    if link.audio() {
        command
            .arg("-vn")
            .arg("-c:a")
            .arg(if link.format() == "wav" {
                "pcm_s16le"
            } else {
                "libmp3lame"
            })
            .arg("-ac")
            .arg(if link.channel_index == 0 { "1" } else { "2" });
    } else {
        command.arg("-c").arg("copy");
    }
    let status = command
        .arg(&target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() || !target.is_file() {
        return Err("转换失败".to_owned());
    }
    if target != *input {
        let _ = fs::remove_file(input);
    }
    let _ = tx.send(Event::Progress(
        id.to_owned(),
        TaskPatch {
            progress: Some(1.0),
            ..empty_patch()
        },
    ));
    Ok(target)
}

fn stream_lines<R: Read + Send + 'static>(reader: R, tx: Sender<String>) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        if tx.send(line).is_err() {
            break;
        }
    }
}

fn download_note(
    id: &str,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let out_dir = Path::new(&config.download_dir).join(safe_name(&link.title));
    fs::create_dir_all(&out_dir).map_err(|error| error.to_string())?;
    let http = client(config, true)?;
    let width = link.images.len().to_string().len().max(2);
    for (index, candidates) in link.images.iter().enumerate() {
        let staged = out_dir.join(format!("{:0width$}.part", index + 1, width = width));
        let mut saved = false;
        for round in 0..3 {
            if round > 0 {
                thread::sleep(Duration::from_millis(800 * round as u64));
            }
            for candidate in candidates {
                if let Ok(bytes) = fetch_image(&http, candidate) {
                    fs::write(&staged, &bytes).map_err(|error| error.to_string())?;
                    let extension = image_ext(&bytes, candidate);
                    fs::rename(
                        &staged,
                        out_dir.join(format!(
                            "{:0width$}.{}",
                            index + 1,
                            extension,
                            width = width
                        )),
                    )
                    .map_err(|error| error.to_string())?;
                    saved = true;
                    break;
                }
            }
            if saved {
                break;
            }
        }
        if !saved {
            let _ = fs::remove_file(&staged);
            return Err(format!("第 {}/{} 张失败", index + 1, link.images.len()));
        }
        let _ = tx.send(Event::Progress(
            id.to_owned(),
            TaskPatch {
                progress: Some((index + 1) as f32 / link.images.len() as f32),
                size: Some(format!("{}/{}", index + 1, link.images.len())),
                ..empty_patch()
            },
        ));
    }
    Ok(out_dir)
}

fn fetch_image(http: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = http
        .get(url)
        .header("Referer", "https://www.douyin.com/")
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    response
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if image_ext(&bytes, url) == "bin" || bytes.len() < 1024 {
        return Err("图片不完整".to_owned());
    }
    Ok(bytes)
}

fn image_ext(bytes: &[u8], url: &str) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if url.to_ascii_lowercase().contains(".jpeg")
        || url.to_ascii_lowercase().contains(".jpg")
    {
        "jpg"
    } else if url.to_ascii_lowercase().contains(".png") {
        "png"
    } else if url.to_ascii_lowercase().contains(".webp") {
        "webp"
    } else {
        "bin"
    }
}

fn capture_line(
    id: &str,
    line: &str,
    output: &mut String,
    error_detail: &mut String,
    tx: &Sender<Event>,
) {
    if let Some(patch) = parse_progress(line) {
        let _ = tx.send(Event::Progress(id.to_owned(), patch));
    } else if Path::new(line).is_absolute() && !line.starts_with('[') {
        *output = line.to_owned();
    } else if line.contains("ERROR") {
        *error_detail = friendly(line.to_owned());
        let _ = tx.send(Event::Progress(
            id.to_owned(),
            TaskPatch {
                error: Some(error_detail.clone()),
                ..empty_patch()
            },
        ));
    }
}

fn parse_progress(line: &str) -> Option<TaskPatch> {
    if !line.starts_with("[download]") || !line.contains('%') {
        return None;
    }
    let percent = line
        .split_whitespace()
        .find_map(|word| word.strip_suffix('%')?.parse::<f32>().ok())?
        / 100.0;
    let size = line
        .split(" of ")
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .unwrap_or("")
        .to_owned();
    let speed = line
        .split("at ")
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .unwrap_or("")
        .to_owned();
    Some(TaskPatch {
        progress: Some(percent.clamp(0.0, 1.0)),
        size: if size.is_empty() { None } else { Some(size) },
        speed: if speed.is_empty() { None } else { Some(speed) },
        ..empty_patch()
    })
}

fn safe_name(name: &str) -> String {
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut safe: String = collapsed
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    while safe.ends_with(' ') || safe.ends_with('.') {
        safe.pop();
    }
    if safe.is_empty() {
        return "图集".to_owned();
    }
    let upper = safe.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        safe.insert(0, '_');
    }
    let mut truncated: String = safe.chars().take(80).collect();
    while truncated.ends_with([' ', '.']) {
        truncated.pop();
    }
    if truncated.is_empty() {
        "图集".to_owned()
    } else {
        truncated
    }
}

fn install_components(root: &Path, config: &Config) -> Result<(), String> {
    let bin = root.join("bin");
    let components = paths::components();
    fs::create_dir_all(&bin).map_err(|error| error.to_string())?;
    fs::create_dir_all(&components).map_err(|error| error.to_string())?;
    let http = client(config, true)?;
    let ytdlp = bin.join("yt-dlp.exe");
    if !ytdlp.is_file() {
        download_file(&http, YTDLP_URL, &ytdlp, None)?;
    }
    let archive = components.join("ffmpeg.zip");
    if !archive.is_file()
        || archive.metadata().map_err(|error| error.to_string())?.len() > MAX_COMPONENT_BYTES * 2
    {
        download_file(&http, FFMPEG_URL, &archive, None)?;
    }
    for entry in fs::read_dir(&components).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().is_some_and(|extension| extension == "zip")
            && path.file_name().is_some_and(|name| name != "ffmpeg.zip")
        {
            let _ = fs::remove_file(path);
        }
    }
    for part in ffmpeg_parts(&archive, &components, MAX_COMPONENT_BYTES)? {
        extract(&part, &bin)?;
    }
    join_parts(&bin)?;
    if !bin.join("ffmpeg.exe").is_file() {
        return Err("组件未包含 ffmpeg.exe".to_owned());
    }
    Ok(())
}

fn ffmpeg_parts(archive: &Path, out: &Path, limit: u64) -> Result<Vec<PathBuf>, String> {
    let file = fs::File::open(archive).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut groups: [Vec<(String, u64)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|error| error.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|error| error.to_string())?
            .into_owned();
        let Some((_, relative)) = name.rsplit_once("/bin/") else {
            continue;
        };
        if relative.is_empty() || relative.contains('/') || relative.contains('\\') {
            continue;
        }
        let lower = relative.to_ascii_lowercase();
        let group = if lower.starts_with("av")
            || lower.starts_with("sw")
            || lower.starts_with("postproc")
        {
            0
        } else if lower.starts_with("ffmpeg") || lower.starts_with("ffprobe") {
            1
        } else if lower.starts_with("ffplay") {
            continue;
        } else {
            2
        };
        groups[group].push((name, entry.size()));
    }
    let mut parts = Vec::new();
    for (group, entries) in groups.iter_mut().enumerate() {
        let mut chunk = Vec::new();
        let mut chunk_bytes = 0;
        let mut chunk_index = 0;
        let mut flush = |chunk: Vec<(String, u64)>,
                         chunk_index: usize|
         -> Result<PathBuf, String> {
            let part = out.join(format!("{group}.{chunk_index:03}.zip"));
            let mut writer =
                zip::ZipWriter::new(fs::File::create(&part).map_err(|error| error.to_string())?);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, size) in &chunk {
                let mut source = zip.by_name(name).map_err(|error| error.to_string())?;
                if *size <= limit {
                    writer
                        .start_file(name, options)
                        .map_err(|error| error.to_string())?;
                    std::io::copy(&mut source, &mut writer).map_err(|error| error.to_string())?;
                } else {
                    let mut buffer = vec![0_u8; 1024 * 1024];
                    let mut fragment = 0;
                    let mut written = 0_u64;
                    loop {
                        if written >= *size {
                            break;
                        }
                        let want = limit.min(buffer.len() as u64) as usize;
                        let read = source
                            .read(&mut buffer[..want])
                            .map_err(|error| error.to_string())?;
                        if read == 0 {
                            break;
                        }
                        let fragment_name = format!("{name}.part.{fragment:03}");
                        writer
                            .start_file(&fragment_name, options)
                            .map_err(|error| error.to_string())?;
                        writer
                            .write_all(&buffer[..read])
                            .map_err(|error| error.to_string())?;
                        written += read as u64;
                        fragment += 1;
                    }
                }
            }
            writer.finish().map_err(|error| error.to_string())?;
            if part.metadata().map_err(|error| error.to_string())?.len() > limit {
                return Err("组件超过 100 MB".to_owned());
            }
            Ok(part)
        };
        for (name, size) in std::mem::take(entries) {
            if !chunk.is_empty() && (chunk_bytes + size.min(limit) > limit || chunk.len() >= 24) {
                parts.push(flush(std::mem::take(&mut chunk), chunk_index)?);
                chunk_index += 1;
                chunk_bytes = 0;
            }
            chunk_bytes += size.min(limit);
            chunk.push((name, size));
        }
        if !chunk.is_empty() {
            parts.push(flush(chunk, chunk_index)?);
        }
    }
    if parts.is_empty() {
        return Err("下载包缺少 bin 文件".to_owned());
    }
    Ok(parts)
}

fn download_file(
    http: &reqwest::blocking::Client,
    url: &str,
    target: &Path,
    max: Option<u64>,
) -> Result<u64, String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut response = http
        .get(url)
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?;
    if let Some(max) = max {
        if response.content_length().is_some_and(|length| length > max) {
            return Err("下载包超过 100 MB".to_owned());
        }
    }
    let mut file = fs::File::create(target).map_err(|error| error.to_string())?;
    let size = std::io::copy(&mut response, &mut file).map_err(|error| error.to_string())?;
    if max.is_some_and(|max| size > max) {
        let _ = fs::remove_file(target);
        return Err("下载包超过 100 MB".to_owned());
    }
    Ok(size)
}

fn extract(archive: &Path, out: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|error| error.to_string())?;
        let name = entry
            .name()
            .map_err(|error| error.to_string())?
            .into_owned();
        let Some(target) = component_target(&name) else {
            continue;
        };
        let mut file = fs::File::create(out.join(&target)).map_err(|error| error.to_string())?;
        std::io::copy(&mut entry, &mut file).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn join_parts(bin: &Path) -> Result<(), String> {
    let mut fragments: Vec<(String, u32, PathBuf)> = Vec::new();
    for entry in fs::read_dir(bin).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((target, index)) = name.rsplit_once(".part.") else {
            continue;
        };
        let Ok(index) = index.parse::<u32>() else {
            continue;
        };
        fragments.push((target.to_owned(), index, path));
    }
    fragments.sort();
    let mut groups: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for (target, _, path) in fragments {
        if groups.last().is_some_and(|(name, _)| name == &target) {
            groups.last_mut().expect("group").1.push(path);
        } else {
            groups.push((target, vec![path]));
        }
    }
    for (target, paths) in groups {
        let mut output = fs::File::create(bin.join(target)).map_err(|error| error.to_string())?;
        for path in paths {
            let mut source = fs::File::open(&path).map_err(|error| error.to_string())?;
            std::io::copy(&mut source, &mut output).map_err(|error| error.to_string())?;
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

fn component_target(name: &str) -> Option<String> {
    let Some((_, relative)) = name.rsplit_once("/bin/") else {
        return None;
    };
    if relative.is_empty() || relative.contains('/') || relative.contains('\\') {
        return None;
    }
    Some(relative.to_owned())
}

fn friendly(error: String) -> String {
    let text = error.lines().last().unwrap_or(&error).trim();
    if text.is_empty() {
        "无法完成".to_owned()
    } else {
        text.chars().take(160).collect()
    }
}

pub fn load_config() -> Config {
    fs::read_to_string(paths::data().join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn events() -> (Sender<Event>, Receiver<Event>) {
    mpsc::channel()
}

pub fn log(root: &Path, message: &str) {
    let _ = fs::create_dir_all(root.join("logs"));
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default();
    let line = format!("{seconds} {message}\n");
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("logs/app.log"))
        .and_then(|mut file| file.write_all(line.as_bytes()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_line_becomes_patch() {
        let patch = parse_progress("[download]  42.5% of 10.00MiB at 2.00MiB/s ETA 00:03")
            .expect("progress");
        assert_eq!(patch.progress, Some(0.425));
        assert_eq!(patch.size.as_deref(), Some("10.00MiB"));
        assert_eq!(patch.speed.as_deref(), Some("2.00MiB/s"));
    }

    #[test]
    fn safe_name_is_valid_windows_directory_name() {
        let title = "Midjourney V8.2出图分享✨。我这次出的图融合了一些耳廓狐的元素，东方幻想风格。\n需要原图关注后私信我，这边看到之后回关发原图，抖上面发图功能需要互相关注～\n喜欢的话，可以给咱点点赞或者收藏关注嘛😘，可以的话这边会一直更新下去～\n#AIGC  #midjourney  #文生图#狐耳少女 #提示词";
        let name = safe_name(title);
        assert!(!name.contains('\n'));
        assert!(!name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        }));
        assert!(!name.ends_with([' ', '.']));
        let root = std::env::temp_dir().join(format!("jiudown-name-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        fs::create_dir(root.join(&name)).expect("create album directory");
        fs::remove_dir_all(&root).expect("cleanup");

        assert_eq!(safe_name("  "), "图集");
        assert_eq!(safe_name("CON"), "_CON");
        assert_eq!(safe_name("lpt9 "), "_lpt9");
        let long = "第12集：日系青春胶片风格 ".repeat(20);
        let short = safe_name(&long);
        assert_eq!(short.chars().count(), 80);
        assert!(!short.ends_with([' ', '.']));
        let root = std::env::temp_dir().join(format!("jiudown-long-name-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        fs::create_dir(root.join(&short)).expect("create long album directory");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn note_router_and_ld_json_merge() {
        let item = serde_json::json!({
            "desc": "标题",
            "images": [{"url_list": ["https://example.com/a.jpeg", "https://example.com/a.webp"]}]
        });
        let router = serde_json::json!({
            "loaderData": {"page": {"videoInfoRes": {"item_list": [item]}}}
        });
        let html = format!(
            "<script>_ROUTER_DATA = {};</script><script type=\"application/ld+json\">{}</script>",
            router,
            serde_json::json!({
                "headline": "标题",
                "image": ["https://example.com/b.webp"]
            })
        );
        let parsed = router_data(&html).expect("router data");
        let parsed_item = router_item(&parsed).expect("item");
        assert_eq!(parsed_item["desc"], "标题");
        let blocks = script_blocks(&html, "application/ld+json");
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            pure_note_id("https://www.douyin.com/note/1234567890"),
            Some("1234567890".to_owned())
        );
        assert_eq!(
            image_ext(b"\x89PNG\r\n\x1a\n", "https://example.com/a"),
            "png"
        );
    }

    #[test]
    fn full_ffmpeg_archive_splits_into_components() {
        let root = std::env::temp_dir().join(format!("jiudown-part-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp root");
        let archive = root.join("full.zip");
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).expect("archive"));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let names = [
            "ffmpeg-9.0.2-full_build-shared/bin/ffmpeg.exe",
            "ffmpeg-9.0.2-full_build-shared/bin/swresample-6.dll",
            "ffmpeg-9.0.2-full_build-shared/bin/libwinpthread-1.dll",
            "ffmpeg-9.0.2-full_build-shared/LICENSE",
        ];
        for name in names {
            writer.start_file(name, options).expect("start file");
            writer.write_all(b"test").expect("write file");
        }
        writer
            .start_file("ffmpeg-9.0.2-full_build-shared/bin/avcodec-62.dll", options)
            .expect("large file");
        writer.write_all(&vec![b'x'; 10_000]).expect("large bytes");
        writer.finish().expect("finish archive");
        let parts = ffmpeg_parts(&archive, &root, 4096).expect("parts");
        assert!(parts.len() >= 3);
        assert!(
            parts
                .iter()
                .all(|part| { part.metadata().expect("part size").len() <= 4096 })
        );
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("bin");
        for part in parts {
            extract(&part, &bin).expect("extract");
        }
        join_parts(&bin).expect("join fragments");
        assert!(bin.join("ffmpeg.exe").is_file());
        assert!(bin.join("avcodec-62.dll").is_file());
        assert!(bin.join("libwinpthread-1.dll").is_file());
        assert!(!bin.join("LICENSE").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore]
    fn real_full_archive_splits_and_rejoins() {
        let archive = PathBuf::from(std::env::var("JIUDOWN_FFMPEG_ZIP").expect("archive path"));
        let root = std::env::temp_dir().join(format!("jiudown-real-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp root");
        let parts = ffmpeg_parts(&archive, &root, MAX_COMPONENT_BYTES).expect("parts");
        assert!(
            parts
                .iter()
                .all(|part| { part.metadata().expect("part size").len() < MAX_COMPONENT_BYTES })
        );
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("bin");
        for part in parts {
            extract(&part, &bin).expect("extract");
        }
        join_parts(&bin).expect("join fragments");
        assert!(bin.join("ffmpeg.exe").is_file());
        assert!(fs::metadata(bin.join("avcodec-63.dll")).expect("dll").len() > MAX_COMPONENT_BYTES);
        let output = Command::new(bin.join("ffmpeg.exe"))
            .arg("-version")
            .output()
            .expect("run ffmpeg");
        assert!(output.status.success());
        let _ = fs::remove_dir_all(&root);
    }
}
