use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    model::{PageManifest, PageResource},
    routing,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Category {
    Video,
    Audio,
    Image,
    Cover,
    Icon,
    Font,
    Subtitle,
    Document,
    Archive,
    Software,
    Data,
    Torrent,
    Magnet,
    File,
}

impl Category {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Video => "视频",
            Self::Audio => "音频",
            Self::Image => "图片",
            Self::Cover => "封面",
            Self::Icon => "图标",
            Self::Font => "字体",
            Self::Subtitle => "字幕",
            Self::Document => "文档",
            Self::Archive => "压缩包",
            Self::Software => "软件包",
            Self::Data => "数据",
            Self::Torrent => "种子",
            Self::Magnet => "磁力链",
            Self::File => "文件",
        }
    }

    pub(crate) fn route(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Image | Self::Cover | Self::Icon => "image",
            Self::Torrent => "torrent",
            Self::Magnet => "magnet",
            _ => "file",
        }
    }

    pub(crate) fn detail(hint: &str) -> Option<Self> {
        Some(match hint {
            "icon" => Self::Icon,
            "cover" => Self::Cover,
            "font" => Self::Font,
            "subtitle" => Self::Subtitle,
            "document" => Self::Document,
            "archive" => Self::Archive,
            _ => return None,
        })
    }

    fn extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "ico" | "icns" => Self::Icon,
            "woff" | "woff2" | "ttf" | "otf" | "ttc" | "eot" => Self::Font,
            "vtt" | "srt" | "ass" | "ssa" => Self::Subtitle,
            "pdf" | "doc" | "docx" | "odt" | "ods" | "xls" | "xlsx" | "ppt" | "pptx" | "epub"
            | "txt" => Self::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" => Self::Archive,
            "msi" | "exe" | "apk" | "dmg" | "iso" => Self::Software,
            "json" | "xml" | "csv" => Self::Data,
            _ => return None,
        })
    }

    fn ancillary(self) -> bool {
        matches!(self, Self::Font | Self::Icon | Self::Subtitle | Self::Cover)
    }
}

impl PageResource {
    pub(crate) fn category(&self) -> Category {
        if let Some(category) = self.category {
            return category;
        }
        let fallback = match self.kind.as_str() {
            "video" => return Category::Video,
            "audio" => return Category::Audio,
            "magnet" => return Category::Magnet,
            "torrent" => return Category::Torrent,
            "image" => Category::Image,
            _ => Category::File,
        };
        let matching = |category: &Category| {
            fallback == Category::File || category.route() == fallback.route()
        };
        Url::parse(&self.url)
            .ok()
            .and_then(|url| routing::suffix(&url))
            .and_then(|suffix| Category::extension(&suffix))
            .filter(matching)
            .or_else(|| {
                self.name
                    .rsplit_once('.')
                    .and_then(|(_, ext)| Category::extension(&ext.to_ascii_lowercase()))
                    .filter(matching)
            })
            .unwrap_or(fallback)
    }
}

#[derive(Clone, Default, Eq, PartialEq)]
pub(crate) enum Focus {
    #[default]
    Auto,
    Media(Category),
    Resource(String),
    Attachments,
}

impl PageManifest {
    /// Group once when the result reaches the UI. Removing a main item must
    /// never promote its cover or select a previously hidden row.
    pub(crate) fn prepare_choices(&mut self) {
        for item in &mut self.resources {
            item.category = Some(item.category());
        }
        let has = |category| self.resources.iter().any(|r| r.category == Some(category));
        let focus = match self.focus {
            Focus::Media(category) => Some(category),
            Focus::Attachments => None,
            _ => [Category::Video, Category::Audio]
                .into_iter()
                .find(|&c| has(c)),
        };
        let files = self.resources.iter().any(|r| {
            let c = r.category();
            !c.ancillary() && !matches!(c, Category::Image | Category::Audio | Category::Video)
        });
        let primary = |r: &PageResource| {
            let c = r.category();
            match (&self.focus, focus) {
                (Focus::Resource(url), _) => r.url == *url,
                (Focus::Attachments, _) => c != Category::Cover,
                (_, Some(focus)) => c == focus,
                _ => !c.ancillary() && !(files && c == Category::Image),
            }
        };
        self.resources.sort_by_key(|item| !primary(item));
        self.primary_count = self.resources.partition_point(primary);
        for other in &mut self.resources[self.primary_count..] {
            other.selected = false;
        }
    }

    pub(crate) fn take_selected(&mut self) -> Vec<PageResource> {
        self.primary_count = self.resources[..self.primary_count]
            .iter()
            .filter(|r| !r.selected)
            .count();
        self.resources.extract_if(.., |r| r.selected).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resource_type::observed_kind, static_page};

    #[test]
    fn mixed_video_page_keeps_secondary_choices_optional_and_downloadable() {
        let page = Url::parse("https://example.org/watch").unwrap();
        let font = page.join("/network-font").unwrap();
        let mislabeled = page.join("/stream.ico").unwrap();
        let html = r#"<meta property="og:type" content="video.movie">
            <link rel="icon" href="/badge.svg"><link rel="preload" as="font" href="/typeface">
            <video src="/stream.ico" poster="/cover.jpg"><track src="/captions"></video>
            <a href="/MANUAL.PDF">Guide</a><img src="/portrait.png">"#;
        let network = [
            (
                font.as_str(),
                observed_kind(&font, "font/woff2", false).unwrap(),
                None,
            ),
            (
                mislabeled.as_str(),
                observed_kind(&mislabeled, "video/mp4", false).unwrap(),
                None,
            ),
            ("https://example.org/badge.svg", "image", None),
        ];
        let mut manifest = static_page::extract_with_network(&page, html, network);
        manifest.prepare_choices();
        assert_eq!(manifest.primary_count, 1);
        assert_eq!(manifest.resources[0].category(), Category::Video);
        assert!(manifest.resources[0].selected);
        assert!(manifest.resources[1..].iter().all(|r| !r.selected));
        for (path, category) in [
            ("badge.svg", Category::Icon),
            ("cover.jpg", Category::Cover),
            ("typeface", Category::Font),
            ("captions", Category::Subtitle),
            ("MANUAL.PDF", Category::Document),
            ("portrait.png", Category::Image),
            ("network-font", Category::Font),
        ] {
            let item = manifest
                .resources
                .iter_mut()
                .find(|r| r.url == page.join(path).unwrap().as_str())
                .unwrap();
            assert_eq!(item.category(), category);
            item.selected = path == "network-font";
        }
        let added = manifest.take_selected();
        assert_eq!(
            added
                .iter()
                .map(|r| r.category().label())
                .collect::<Vec<_>>(),
            ["视频", "字体"]
        );
        assert_eq!(manifest.primary_count, 0);
        assert_eq!(manifest.resources.len(), 6);
        assert!(manifest.take_selected().is_empty());
    }

    #[test]
    fn primary_choices_follow_the_page_content() {
        let page = Url::parse("https://example.org/").unwrap();
        for (html, main) in [
            (
                "<a href='/assets/body.woff2'>Typeface</a><img src='badge.ICO'>",
                None,
            ),
            (
                "<img src='art.jpg'><link rel='icon' href='icon.png'>",
                Some(Category::Image),
            ),
            (
                "<img src='logo.png'><a href='guide.pdf'>Guide</a>",
                Some(Category::Document),
            ),
            (
                "<meta property='og:type' content='music.song'><video src='teaser.mp4'></video><audio src='song.mp3'></audio>",
                Some(Category::Audio),
            ),
            (
                "<meta property='og:type' content='video.movie'><img src='thumbnail.jpg'>",
                None,
            ),
        ] {
            let mut manifest = static_page::extract(&page, html);
            manifest.prepare_choices();
            assert_eq!(manifest.primary_count, usize::from(main.is_some()));
            assert_eq!(
                manifest
                    .resources
                    .iter()
                    .filter(|r| r.selected)
                    .map(PageResource::category)
                    .collect::<Vec<_>>(),
                main.into_iter().collect::<Vec<_>>()
            );
        }
    }
}
