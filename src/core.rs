use crate::model::{Config, Level, Link, MediaBackend, PageResource, Task};
pub(crate) use crate::process::command as worker_command;
use crate::{bt, http_asset, paths, runtime};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

mod audio;
mod components;
mod dash;
mod ext_scrapers;
mod gallery;
mod hls;
mod m3u8dl;
mod media;
mod progressive;
mod resolver;
mod segments;
mod transcode;
mod web_video;

use components::install_components;
use gallery::download_note;
use media::download;

const BOT_UA: &str = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
const MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

pub enum Event {
    FileResolved(
        String,
        PageResource,
        Option<crate::resource_format::FileSignature>,
    ),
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
    pub media_backend: MediaBackend,
}

pub struct Core {
    tx: Sender<Event>,
    resolver: mpsc::SyncSender<resolver::Request>,
    pub config: Config,
}

impl Core {
    pub fn new(tx: Sender<Event>, config: Config) -> Self {
        let resolver = resolver::start(tx.clone());
        Self {
            tx,
            config,
            resolver,
        }
    }

    pub fn root(&self) -> PathBuf {
        paths::root()
    }

    pub fn ytdlp(&self) -> PathBuf {
        paths::bin().join(paths::bin_name("yt-dlp"))
    }

    pub fn ffmpeg(&self) -> PathBuf {
        paths::bin().join(paths::bin_name("ffmpeg"))
    }

    pub fn core_available(&self) -> bool {
        runtime::available(&self.ytdlp()) && runtime::available(&self.ffmpeg())
    }

    pub fn save(&self) {
        let data = paths::data();
        let _ = fs::create_dir_all(&data);
        if let Ok(text) = serde_json::to_string_pretty(&self.config) {
            let _ = fs::write(data.join("config.json"), text);
        }
    }

    pub fn resolve(&self, link: &Link) {
        let request = resolver::Request {
            link: link.clone(),
            config: self.config.clone(),
            ytdlp: self.ytdlp(),
        };
        if self.resolver.try_send(request).is_err() {
            let _ = self.tx.send(Event::Resolved(
                link.id.clone(),
                Err("解析队列已满，请稍后重新解析".to_owned()),
            ));
        }
    }

    pub fn install(&self) {
        let (tx, config, root) = (self.tx.clone(), self.config.clone(), paths::root());
        thread::spawn(move || {
            let result = install_components(&root, &config);
            let _ = tx.send(Event::Installed(result.map_err(friendly)));
        });
    }

    pub fn start(&self, task: &Task) {
        let (id, exe, ffmpeg, mut config, link) = (
            task.id.clone(),
            self.ytdlp(),
            self.ffmpeg(),
            self.config.clone(),
            task.link.clone(),
        );
        if let Some(folder) = link.folder.as_deref().filter(|f| !f.is_empty()) {
            let target = Path::new(&config.download_dir).join(folder);
            let _ = fs::create_dir_all(&target);
            config.download_dir = target.to_string_lossy().into_owned();
        }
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
                http_asset::download(&id, &link, &config, &tx)
            } else if link.gallery() {
                download_note(&id, &config, &link, &tx)
            } else {
                match link.media_backend {
                    MediaBackend::Hls => hls::download(&id, &exe, &ffmpeg, &config, &link, &tx),
                    MediaBackend::Dash => dash::download(&id, &exe, &ffmpeg, &config, &link, &tx),
                    MediaBackend::DirectMp4 => {
                        progressive::download(&id, &ffmpeg, &config, &link, &tx)
                    }
                    MediaBackend::DirectMatroska(source) => {
                        web_video::download(&id, &ffmpeg, &config, &link, &tx, source)
                    }
                    MediaBackend::DirectAudio(source) => {
                        audio::download(&id, &ffmpeg, &config, &link, &tx, source)
                    }
                    MediaBackend::Compatibility | MediaBackend::PublicCompatibility => {
                        download(&id, &exe, &ffmpeg, &config, &link, &tx)
                    }
                }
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
