use serde::{Deserialize, Serialize};

pub const FORMATS: [&str; 4] = ["mp4", "flv", "mp3", "wav"];
pub const CHANNELS: [&str; 2] = ["单声道", "双声道"];
pub const MAX_COMPONENT_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Queued,
    Working,
    Done,
    Failed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "等待",
            Self::Working => "进行中",
            Self::Done => "完成",
            Self::Failed => "失败",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Level {
    pub label: String,
    pub selector: String,
    pub height: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TorrentFile {
    pub index: usize,
    pub path: String,
    pub size: u64,
    #[serde(default = "selected_by_default")]
    pub selected: bool,
}

fn selected_by_default() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TorrentManifest {
    pub hash: String,
    pub files: Vec<TorrentFile>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PageResource {
    pub url: String,
    pub name: String,
    pub kind: String,
    pub referer: String,
    #[serde(default = "selected_by_default")]
    pub selected: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PageManifest {
    pub title: String,
    pub resources: Vec<PageResource>,
    pub truncated: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub torrent_file: Option<std::path::PathBuf>,
    #[serde(default)]
    pub torrent_manifest: Option<TorrentManifest>,
    #[serde(default)]
    pub scrape_page: bool,
    #[serde(default)]
    pub page_manifest: Option<PageManifest>,
    #[serde(default)]
    pub page_resource: Option<PageResource>,
    pub title: String,
    pub levels: Vec<Level>,
    pub quality_index: usize,
    pub format_index: usize,
    pub channel_index: usize,
    pub images: Vec<Vec<String>>,
    pub busy: bool,
    pub resolved: bool,
    pub error: String,
}

impl Link {
    pub fn new(url: String, format_index: usize) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            url,
            torrent_file: None,
            torrent_manifest: None,
            scrape_page: false,
            page_manifest: None,
            page_resource: None,
            title: String::new(),
            levels: Vec::new(),
            quality_index: 0,
            format_index,
            channel_index: 1,
            images: Vec::new(),
            busy: true,
            resolved: false,
            error: String::new(),
        }
    }

    pub fn ready(&self) -> bool {
        self.resolved
            && !self.busy
            && self.error.is_empty()
            && self.page_manifest.is_none()
            && (!self.torrent()
                || self
                    .torrent_manifest
                    .as_ref()
                    .is_some_and(|manifest| manifest.files.iter().any(|file| file.selected)))
    }

    pub fn gallery(&self) -> bool {
        !self.images.is_empty()
    }

    pub fn magnet(&self) -> bool {
        self.url.starts_with("magnet:")
    }

    pub fn torrent(&self) -> bool {
        self.magnet()
            || self.torrent_file.is_some()
            || self
                .page_resource
                .as_ref()
                .is_some_and(|resource| resource.kind == "torrent")
    }

    pub fn direct_resource(&self) -> bool {
        self.page_resource
            .as_ref()
            .is_some_and(|resource| matches!(resource.kind.as_str(), "file" | "image"))
    }
    pub fn source(&self) -> String {
        self.torrent_file
            .as_ref()
            .map_or_else(|| self.url.clone(), |path| path.display().to_string())
    }

    pub fn audio(&self) -> bool {
        matches!(self.format_index, 2 | 3)
    }

    pub fn format(&self) -> &'static str {
        if self.magnet() {
            "磁力链"
        } else if self.torrent_file.is_some() {
            "种子文件"
        } else if self.direct_resource() {
            "原始文件"
        } else {
            FORMATS[self.format_index]
        }
    }

    pub fn quality(&self) -> String {
        if self.torrent() {
            self.torrent_manifest.as_ref().map_or_else(
                || "原始文件".to_owned(),
                |manifest| {
                    format!(
                        "{} 个文件",
                        manifest.files.iter().filter(|file| file.selected).count()
                    )
                },
            )
        } else if self.direct_resource() {
            "网页资源".to_owned()
        } else if self.gallery() {
            format!("{} 张", self.images.len())
        } else if self.audio() {
            CHANNELS[self.channel_index].to_owned()
        } else {
            self.levels
                .get(self.quality_index)
                .map(|level| level.label.clone())
                .unwrap_or_else(|| "默认".to_owned())
        }
    }

    pub fn selector(&self) -> String {
        if self.audio() {
            "bestaudio/best".to_owned()
        } else if let Some(level) = self.levels.get(self.quality_index) {
            [level.selector.as_str(), "bestaudio/best"].join("+")
        } else {
            "bestvideo+bestaudio/best".to_owned()
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub link: Link,
    pub state: State,
    pub progress: f32,
    pub speed: String,
    pub size: String,
    pub error: String,
    pub output: String,
    pub started: bool,
}

impl Task {
    pub fn new(link: Link) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            link,
            state: State::Queued,
            progress: 0.0,
            speed: String::new(),
            size: String::new(),
            error: String::new(),
            output: String::new(),
            started: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub download_dir: String,
    pub max_tasks: usize,
    pub speed_limit: u64,
    pub proxy: String,
    pub cookie_browser: String,
    pub playlist_limit: usize,
    pub default_quality: String,
    pub default_format: String,
    #[serde(default)]
    pub scrape_dynamic: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            download_dir: default_dir(),
            max_tasks: 2,
            speed_limit: 0,
            proxy: String::new(),
            cookie_browser: "不使用".to_owned(),
            playlist_limit: 1,
            default_quality: "720P".to_owned(),
            default_format: "mp4".to_owned(),
            scrape_dynamic: false,
        }
    }
}

pub fn default_dir() -> String {
    crate::paths::default_download_dir()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_link_cannot_download() {
        let link = Link::new("https://example.com/video".to_owned(), 0);
        assert!(!link.ready());
        assert!(link.busy);
        assert!(!link.resolved);
    }

    #[test]
    fn webpage_is_a_selection_step_and_old_records_remain_readable() {
        let resource: PageResource = serde_json::from_value(serde_json::json!({
            "url": "https://example.org/file.pdf", "name": "report", "kind": "file", "referer": "https://example.org"
        })).unwrap();
        assert!(resource.selected);
        let mut page = Link::new("https://example.org".to_owned(), 0);
        page.busy = false;
        page.resolved = true;
        page.page_manifest = Some(PageManifest {
            title: "page".to_owned(),
            resources: vec![resource],
            truncated: false,
        });
        assert!(!page.ready());
        let mut old =
            serde_json::to_value(Link::new("https://example.org/video".to_owned(), 0)).unwrap();
        for key in ["scrape_page", "page_manifest", "page_resource"] {
            old.as_object_mut().unwrap().remove(key);
        }
        assert!(serde_json::from_value::<Link>(old).is_ok());
        let mut old_config = serde_json::to_value(Config::default()).unwrap();
        old_config.as_object_mut().unwrap().remove("scrape_dynamic");
        assert!(
            !serde_json::from_value::<Config>(old_config)
                .unwrap()
                .scrape_dynamic
        );
    }

    #[test]
    fn resolved_link_uses_real_level() {
        let mut link = Link::new("https://example.com/video".to_owned(), 0);
        link.levels = vec![
            Level {
                label: "1080P".to_owned(),
                selector: "301".to_owned(),
                height: 1080,
            },
            Level {
                label: "720P".to_owned(),
                selector: "302".to_owned(),
                height: 720,
            },
        ];
        link.quality_index = 1;
        link.busy = false;
        link.resolved = true;
        assert!(link.ready());
        assert_eq!(link.quality(), "720P");
        assert_eq!(link.selector(), "302+bestaudio/best");
    }

    #[test]
    fn gallery_has_no_media_format() {
        let mut link = Link::new("https://example.com/note/123456".to_owned(), 0);
        link.images = vec![vec!["https://example.com/1.webp".to_owned()]];
        link.busy = false;
        link.resolved = true;
        assert!(link.gallery());
        assert_eq!(link.quality(), "1 张");
    }

    #[test]
    fn unresolved_links_stay_out_of_the_download_queue() {
        let mut pending = Link::new("https://example.com/video".to_owned(), 0);
        assert!(!pending.ready());
        pending.busy = false;
        pending.resolved = true;
        pending.levels.push(Level {
            label: "720P".to_owned(),
            selector: "302".to_owned(),
            height: 720,
        });
        assert!(pending.ready());
        let task = Task::new(pending);
        assert_eq!(task.state, State::Queued);
        assert_eq!(task.link.quality(), "720P");
    }
}
