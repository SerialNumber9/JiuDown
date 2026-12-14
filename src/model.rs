use serde::{Deserialize, Serialize};

use crate::{audio_format::AudioSource, matroska};

pub const FORMATS: [&str; 4] = ["mp4", "flv", "mp3", "wav"];
pub const ORIGINAL_MEDIA: usize = FORMATS.len();
pub const CHANNELS: [&str; 2] = ["单声道", "双声道"];
pub const MAX_COMPONENT_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Queued,
    Working,
    Paused,
    Done,
    Failed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "等待",
            Self::Working => "进行中",
            Self::Paused => "已暂停",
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) category: Option<crate::page_resources::Category>,
    pub url: String,
    pub name: String,
    pub kind: String,
    pub referer: String,
    #[serde(default = "selected_by_default")]
    pub selected: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct PageManifest {
    #[serde(skip)]
    pub(crate) focus: crate::page_resources::Focus,
    #[serde(skip)]
    pub(crate) primary_count: usize,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub resources: Vec<PageResource>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum MediaBackend {
    #[default]
    Compatibility,
    /// This media was resolved without the unavailable configured session.
    PublicCompatibility,
    Hls,
    Dash,
    DirectMp4,
    DirectMatroska(matroska::Source),
    DirectAudio(AudioSource),
}

fn deserialize_backend<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<MediaBackend, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
        Backend(MediaBackend),
        LegacyHls(bool),
    }
    Ok(match Wire::deserialize(input)? {
        Wire::Backend(backend) => backend,
        Wire::LegacyHls(true) => MediaBackend::Hls,
        Wire::LegacyHls(false) => MediaBackend::Compatibility,
    })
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
    pub page_manifest: Option<PageManifest>,
    #[serde(default)]
    pub page_resource: Option<PageResource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default)]
    pub(crate) detected_file: Option<crate::resource_format::FileSignature>,
    #[serde(
        default,
        alias = "native_hls",
        deserialize_with = "deserialize_backend"
    )]
    pub media_backend: MediaBackend,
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
            page_manifest: None,
            page_resource: None,
            folder: None,
            detected_file: None,
            media_backend: MediaBackend::default(),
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
            || crate::routing::remote_torrent(&self.url)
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

    pub fn original_audio(&self) -> bool {
        self.format_index == ORIGINAL_MEDIA
            && matches!(self.media_backend, MediaBackend::DirectAudio(_))
    }

    pub fn original_video(&self) -> bool {
        self.format_index == ORIGINAL_MEDIA
            && matches!(self.media_backend, MediaBackend::DirectMatroska(_))
    }

    pub fn format(&self) -> &'static str {
        if self.magnet() {
            "磁力链"
        } else if self.torrent() {
            "种子文件"
        } else if self.direct_resource() {
            "原始文件"
        } else if let MediaBackend::DirectAudio(source) = self.media_backend
            && self.original_audio()
        {
            source.kind.extension()
        } else if let MediaBackend::DirectMatroska(source) = self.media_backend
            && self.original_video()
        {
            source.container.extension()
        } else {
            FORMATS
                .get(self.format_index)
                .copied()
                .unwrap_or(FORMATS[0])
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
            format!("{}+bestaudio/{}", level.selector, level.selector)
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

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebScraping {
    pub enabled: bool,
    pub dynamic: bool,
}

fn default_language() -> String {
    "zh".to_owned()
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub download_dir: String,
    pub max_tasks: usize,
    pub speed_limit: u64,
    pub proxy: String,
    pub cookie_browser: String,
    #[serde(default = "selected_by_default")]
    pub detect_default_browser: bool,
    pub playlist_limit: usize,
    pub default_quality: String,
    pub default_format: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub web_scraping: WebScraping,
    #[serde(default)]
    pub scrape_with_scrapling: bool,
    #[serde(default)]
    pub download_subtitles: bool,
    #[serde(default)]
    pub embed_thumbnail: bool,
    #[serde(default)]
    pub open_folder_when_done: bool,
}

impl Config {
    pub fn english(&self) -> bool {
        self.language == "en"
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            download_dir: default_dir(),
            max_tasks: 2,
            speed_limit: 0,
            proxy: String::new(),
            cookie_browser: "不使用".to_owned(),
            detect_default_browser: true,
            playlist_limit: 1,
            default_quality: "720P".to_owned(),
            default_format: "mp4".to_owned(),
            language: default_language(),
            web_scraping: WebScraping::default(),
            scrape_with_scrapling: false,
            download_subtitles: false,
            embed_thumbnail: false,
            open_folder_when_done: false,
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
    fn browser_detection_migrates_without_changing_the_selected_session() {
        let defaults = Config::default();
        assert!(defaults.detect_default_browser);
        assert_eq!(defaults.cookie_browser, "不使用");
        for previous in ["不使用", "firefox:work"] {
            let mut old = serde_json::to_value(&defaults).unwrap();
            old.as_object_mut()
                .unwrap()
                .remove("detect_default_browser");
            old["cookie_browser"] = previous.into();
            let mut config: Config = serde_json::from_value(old).unwrap();
            assert!(config.detect_default_browser);
            assert_eq!(config.cookie_browser, previous);
            config.detect_default_browser = false;
            let saved: Config =
                serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
            assert!(!saved.detect_default_browser);
            assert_eq!(saved.cookie_browser, previous);
        }
    }

    #[test]
    fn legacy_hls_selector_retains_its_backend() {
        let mut prior =
            serde_json::to_value(Link::new("https://example.invalid/v.m3u8".into(), 0)).unwrap();
        let fields = prior.as_object_mut().unwrap();
        fields.remove("media_backend");
        fields.insert("native_hls".into(), true.into());
        let link = serde_json::from_value::<Link>(prior).unwrap();
        assert_eq!(link.media_backend, MediaBackend::Hls);
    }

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
            ..Default::default()
        });
        assert!(!page.ready());
        let mut old =
            serde_json::to_value(Link::new("https://example.org/video".to_owned(), 0)).unwrap();
        for key in ["scrape_page", "page_manifest", "page_resource"] {
            old.as_object_mut().unwrap().remove(key);
        }
        assert!(serde_json::from_value::<Link>(old).is_ok());
    }

    #[test]
    fn scraping_defaults_apply_on_upgrade_and_saved_choices_round_trip() {
        let defaults = Config::default();
        assert!(!defaults.web_scraping.enabled && !defaults.web_scraping.dynamic);
        let mut legacy = serde_json::to_value(defaults).unwrap();
        legacy.as_object_mut().unwrap().remove("web_scraping");
        legacy["scrape_dynamic"] = false.into();
        legacy["scrape_with_scrapling"] = true.into();
        let mut config: Config = serde_json::from_value(legacy).unwrap();
        assert!(
            !config.web_scraping.enabled
                && !config.web_scraping.dynamic
                && config.scrape_with_scrapling
        );
        for enabled in [false, true] {
            for dynamic in [false, true] {
                config.web_scraping = WebScraping { enabled, dynamic };
                let restored: Config =
                    serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
                assert_eq!(
                    (restored.web_scraping.enabled, restored.web_scraping.dynamic),
                    (enabled, dynamic)
                );
            }
        }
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
        assert_eq!(link.selector(), "302+bestaudio/302");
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

    #[test]
    fn subtitle_thumbnail_and_auto_open_defaults_and_backward_compat() {
        let defaults = Config::default();
        assert!(!defaults.download_subtitles);
        assert!(!defaults.embed_thumbnail);
        assert!(!defaults.open_folder_when_done);

        let mut legacy = serde_json::to_value(&defaults).unwrap();
        for key in [
            "download_subtitles",
            "embed_thumbnail",
            "open_folder_when_done",
        ] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        let mut config: Config = serde_json::from_value(legacy).unwrap();
        assert!(!config.download_subtitles);
        assert!(!config.embed_thumbnail);
        assert!(!config.open_folder_when_done);

        config.download_subtitles = true;
        config.embed_thumbnail = true;
        config.open_folder_when_done = true;
        let round_trip: Config =
            serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
        assert!(round_trip.download_subtitles);
        assert!(round_trip.embed_thumbnail);
        assert!(round_trip.open_folder_when_done);
    }
}
