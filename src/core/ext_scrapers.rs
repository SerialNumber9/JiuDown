#![allow(dead_code)]

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
};

use url::Url;

use crate::{
    model::{Config, PageManifest, PageResource},
    page_resources::{Category, Focus},
    paths,
};

const MAX_GALLERY_URLS: usize = 500;

const GALLERY_HOSTS: &[&str] = &[
    "pixiv.net",
    "instagram.com",
    "reddit.com",
    "pinterest.com",
    "weibo.com",
    "tumblr.com",
    "deviantart.com",
    "danbooru.donmai.us",
];

const VIDEO_EXTS: &[&str] = &[
    "mp4", "webm", "mov", "mkv", "m4v", "avi", "flv", "ts", "m3u8", "ogv", "3gp",
];

fn find_binary(stem: &str) -> Option<PathBuf> {
    let name = paths::bin_name(stem);
    let local = paths::bin().join(&name);
    if local.is_file() {
        return Some(local);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(&name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub(crate) fn gallery_dl_binary() -> Option<PathBuf> {
    find_binary("gallery-dl")
}

pub(crate) fn lux_binary() -> Option<PathBuf> {
    find_binary("lux")
}

pub(crate) fn is_gallery_site(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    GALLERY_HOSTS.iter().any(|domain| {
        host == *domain || host.ends_with(&format!(".{domain}"))
    })
}

fn is_video_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let path = parsed.path();
    let Some(ext) = path.rsplit('.').next() else {
        return false;
    };
    if ext.contains('/') {
        return false;
    }
    VIDEO_EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

fn filename_from_url(url: &str, index: usize, is_video: bool) -> String {
    if let Ok(parsed) = Url::parse(url)
        && let Some(segment) = parsed
            .path_segments()
            .and_then(|mut segments| segments.rfind(|s| !s.is_empty()))
    {
        return segment.to_owned();
    }
    let ext = if is_video { "mp4" } else { "jpg" };
    format!("item_{:03}.{ext}", index + 1)
}

pub(crate) fn parse_gallery_dl_urls(stdout: &str, referer: &str) -> PageManifest {
    let mut seen = HashSet::new();
    let mut resources = Vec::new();
    let mut truncated = false;

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || !(line.starts_with("http://") || line.starts_with("https://")) {
            continue;
        }
        if !seen.insert(line.to_owned()) {
            continue;
        }
        if resources.len() >= MAX_GALLERY_URLS {
            truncated = true;
            break;
        }
        let video = is_video_url(line);
        let (category, kind) = if video {
            (Category::Video, "video")
        } else {
            (Category::Image, "image")
        };
        let name = filename_from_url(line, resources.len(), video);
        resources.push(PageResource {
            category: Some(category),
            url: line.to_owned(),
            name,
            kind: kind.to_owned(),
            referer: referer.to_owned(),
            selected: true,
        });
    }

    let primary_count = resources.len();
    PageManifest {
        focus: Focus::default(),
        primary_count,
        title: referer.to_owned(),
        folder: None,
        resources,
        truncated,
    }
}

pub(crate) fn lux_command(exe: &Path, url: &str, config: &Config) -> Command {
    let mut cmd = super::worker_command(exe);
    cmd.arg("-m")
        .arg("-o")
        .arg(&config.download_dir)
        .arg(url);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gallery_site_matching() {
        assert!(is_gallery_site("https://www.pixiv.net/artworks/123456"));
        assert!(is_gallery_site("https://instagram.com/p/abc123/"));
        assert!(is_gallery_site("https://old.reddit.com/r/pics/comments/xyz/"));
        assert!(is_gallery_site("https://www.pinterest.com/pin/999/"));
        assert!(is_gallery_site("https://weibo.com/u/123456"));
        assert!(is_gallery_site("https://blog.tumblr.com/post/1"));
        assert!(is_gallery_site("https://www.deviantart.com/artist/art/work-1"));
        assert!(is_gallery_site("https://danbooru.donmai.us/posts/42"));

        assert!(!is_gallery_site("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        assert!(!is_gallery_site("https://notpixiv.net/artworks/1"));
        assert!(!is_gallery_site("not a url"));
    }

    #[test]
    fn parse_gallery_dl_urls_classifies_dedups_and_caps() {
        let stdout = "\
https://cdn.example.com/a/01.jpg
https://cdn.example.com/a/02.png
https://cdn.example.com/a/01.jpg
# comment line
| fallback line
https://cdn.example.com/v/clip.mp4?token=1
https://cdn.example.com/v/anim.webm
";
        let manifest = parse_gallery_dl_urls(stdout, "https://www.pixiv.net/artworks/1");
        assert!(!manifest.truncated);
        assert_eq!(manifest.resources.len(), 4);
        assert_eq!(manifest.primary_count, 4);

        assert_eq!(manifest.resources[0].kind, "image");
        assert_eq!(manifest.resources[0].category, Some(Category::Image));
        assert_eq!(manifest.resources[0].name, "01.jpg");
        assert_eq!(manifest.resources[0].referer, "https://www.pixiv.net/artworks/1");

        assert_eq!(manifest.resources[1].kind, "image");
        assert_eq!(manifest.resources[2].kind, "video");
        assert_eq!(manifest.resources[2].category, Some(Category::Video));
        assert_eq!(manifest.resources[2].name, "clip.mp4");
        assert_eq!(manifest.resources[3].kind, "video");

        // Cap at 500
        let many: String = (0..550)
            .map(|i| format!("https://cdn.example.com/img_{i}.jpg\n"))
            .collect();
        let capped = parse_gallery_dl_urls(&many, "https://www.pixiv.net/artworks/2");
        assert_eq!(capped.resources.len(), 500);
        assert!(capped.truncated);
    }

    #[test]
    fn lux_command_builds_multithreaded_args() {
        let mut config = Config::default();
        config.download_dir = "D:\\Downloads\\JiuDown".to_owned();
        let exe = Path::new("C:\\tools\\lux.exe");
        let cmd = lux_command(exe, "https://www.bilibili.com/video/BV1xx411c7mD", &config);

        assert_eq!(cmd.get_program(), exe);
        let args: Vec<&str> = cmd
            .get_args()
            .map(|a| a.to_str().expect("utf8 arg"))
            .collect();
        assert_eq!(
            args,
            vec![
                "-m",
                "-o",
                "D:\\Downloads\\JiuDown",
                "https://www.bilibili.com/video/BV1xx411c7mD"
            ]
        );
    }
}
