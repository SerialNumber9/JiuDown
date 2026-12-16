//! Materialize only the required auxiliary tools from the portable launcher.
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use ring::digest;
use serde::Deserialize;
use zip::ZipArchive;

const MANIFEST: &str = "runtime.json";
const MAX_MANIFEST: u64 = 32 * 1024;
const MAX_GROUP_BYTES: u64 = 512 * 1024 * 1024;

struct Package {
    root: PathBuf,
    launcher: PathBuf,
    manifest: Vec<u8>,
    groups: HashMap<String, Group>,
}

#[derive(Deserialize)]
struct Group {
    key: String,
    files: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    name: String,
    size: u64,
    sha256: String,
}

pub(crate) fn available(executable: &Path) -> bool {
    package()
        .and_then(|package| package.group(executable))
        .is_some()
        || executable.is_file()
}

pub(crate) fn prepare(executable: &Path) -> Result<PathBuf, String> {
    let Some((package, label, group)) = package().and_then(|package| {
        let (label, group) = package.group(executable)?;
        Some((package, label, group))
    }) else {
        return Ok(executable.to_owned());
    };
    let name = executable.file_name().expect("package member name");
    package
        .materialize(label, group)
        .map(|folder| folder.join(name))
        .map_err(|error| format!("无法准备便携组件 {}：{error}", name.to_string_lossy()))
}

fn package() -> Option<&'static Package> {
    static BUNDLE: OnceLock<Option<Package>> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            let app = crate::paths::exe_dir();
            if !app.ends_with("data/app") || !crate::paths::portable() {
                return None;
            }
            Package::read(app.parent()?.parent()?.to_path_buf()).ok()
        })
        .as_ref()
}

impl Package {
    fn read(root: PathBuf) -> io::Result<Self> {
        let app = root.join("data/app");
        let source = read_limited(File::open(app.join("launcher.txt"))?, 1024)?;
        let source = std::str::from_utf8(&source).map_err(io::Error::other)?;
        let leaf = Path::new(source);
        if leaf.file_name() != Some(leaf.as_os_str())
            || !leaf
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            return Err(invalid("便携版启动器文件名无效"));
        }
        let launcher = root.join(leaf);
        let manifest = read_limited(File::open(app.join(MANIFEST))?, MAX_MANIFEST)?;
        let groups: HashMap<String, Group> =
            serde_json::from_slice(&manifest).map_err(io::Error::other)?;
        for group in groups.values() {
            group.validate()?;
        }
        Ok(Self {
            root,
            launcher,
            manifest,
            groups,
        })
    }

    fn group(&self, executable: &Path) -> Option<(&'static str, &Group)> {
        let name = executable
            .strip_prefix(self.root.join("bin"))
            .ok()?
            .to_str()?;
        let label = match name {
            "yt-dlp.exe" => "extractor",
            "ffmpeg.exe" | "ffprobe.exe" => "ffmpeg",
            "jiudown-bt.exe" => "torrent",
            "jiudown-scrape.exe" => "scrape",
            _ => return None,
        };
        let group = self.groups.get(label)?;
        group
            .files
            .iter()
            .any(|member| member.name == name)
            .then_some((label, group))
    }

    fn materialize(&self, label: &str, group: &Group) -> io::Result<PathBuf> {
        let cache = self.root.join("data/runtime");
        let cache_key = format!("{label}-{}", group.key);
        let folder = cache.join(&cache_key);
        if group.ready(&folder) {
            return Ok(folder);
        }
        fs::create_dir_all(&cache)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(cache.join(format!("{cache_key}.lock")))?;
        lock.lock()?;
        if group.ready(&folder) {
            return Ok(folder);
        }

        let launcher = File::open(&self.launcher).map_err(|error| {
            io::Error::other(format!("请从原便携版 EXE 重新启动应用（{error}）"))
        })?;
        let mut content =
            ZipArchive::new(io::BufReader::new(launcher)).map_err(io::Error::other)?;
        if content.offset() == 0
            || read_limited(
                content.by_name(MANIFEST).map_err(io::Error::other)?,
                MAX_MANIFEST,
            )? != self.manifest
        {
            return Err(invalid("便携版 EXE 已更换，请重新启动应用"));
        }

        let stage = tempfile::Builder::new()
            .prefix("extract-")
            .tempdir_in(&cache)?;
        let prepared = stage.path().join("ready");
        fs::create_dir(&prepared)?;
        for member in &group.files {
            member.extract(&mut content, &prepared)?;
        }
        // Publish only after all files pass verification. Keep the old directory
        // available for rollback while replacing a damaged cache.
        let previous = stage.path().join("previous");
        if folder.exists() {
            fs::rename(&folder, &previous)?;
        }
        if let Err(error) = fs::rename(&prepared, &folder) {
            if previous.exists() && fs::rename(&previous, &folder).is_err() {
                let _ = stage.keep();
            }
            return Err(error);
        }
        Ok(folder)
    }
}

impl Group {
    fn validate(&self) -> io::Result<()> {
        if !valid_hash(&self.key) || !(1..=64).contains(&self.files.len()) {
            return Err(invalid("便携组件清单无效"));
        }
        let mut total = 0u64;
        let mut names = std::collections::HashSet::new();
        for file in &self.files {
            let name = &file.name;
            if !valid_hash(&file.sha256)
                || !name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
                || !matches!(name.rsplit_once('.'), Some((_, "exe" | "dll" | "txt")))
                || !names.insert(name.to_ascii_lowercase())
            {
                return Err(invalid("便携组件包含无效文件名或摘要"));
            }
            total = total.saturating_add(file.size);
        }
        if total > MAX_GROUP_BYTES {
            return Err(invalid("便携组件超过大小上限"));
        }
        Ok(())
    }

    fn ready(&self, folder: &Path) -> bool {
        self.files.iter().all(|member| {
            let path = folder.join(&member.name);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                return false;
            };
            if !meta.is_file() || meta.len() != member.size {
                return false;
            }
            verify_file_sha256(&path, &member.sha256)
        })
    }
}

fn verify_file_sha256(path: &Path, expected_hex: &str) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut sha = digest::Context::new(&digest::SHA256);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let Ok(count) = file.read(&mut buffer) else {
            return false;
        };
        if count == 0 {
            break;
        }
        sha.update(&buffer[..count]);
    }
    sha.finish()
        .as_ref()
        .iter()
        .zip(expected_hex.as_bytes().as_chunks::<2>().0)
        .all(|(byte, pair)| {
            const HEX: &[u8] = b"0123456789abcdef";
            pair[0] == HEX[(byte >> 4) as usize] && pair[1] == HEX[(byte & 0x0f) as usize]
        })
}

impl Member {
    fn extract(
        &self,
        archive: &mut ZipArchive<impl io::Seek + Read>,
        folder: &Path,
    ) -> io::Result<()> {
        let entry = archive
            .by_name(&format!("bin/{}", self.name))
            .map_err(io::Error::other)?;
        if !entry.is_file() || entry.size() != self.size {
            return Err(invalid("内置组件与清单中的大小不匹配"));
        }
        let mut input = entry.take(self.size + 1);
        let mut output = File::create_new(folder.join(&self.name))?;
        let mut sha = digest::Context::new(&digest::SHA256);
        let mut buffer = [0; 64 * 1024];
        let mut written = 0;
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            let bytes = &buffer[..count];
            output.write_all(bytes)?;
            sha.update(bytes);
            written += count as u64;
        }
        if written != self.size
            || !sha
                .finish()
                .as_ref()
                .iter()
                .zip(self.sha256.as_bytes().as_chunks::<2>().0)
                .all(|(byte, pair)| {
                    const HEX: &[u8] = b"0123456789abcdef";
                    *pair == [HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]
                })
        {
            return Err(invalid("内置组件的 SHA256 校验失败"));
        }
        Ok(())
    }
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read_limited(input: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid("便携组件清单超过大小上限"));
    }
    Ok(bytes)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{Core, Event},
        model::{Config, Link, State, Task},
    };
    use std::{sync::mpsc, time::Duration};

    #[test]
    #[ignore = "run tools/verify_portable_runtime.py on a built portable launcher"]
    fn portable_runtime_fixture() {
        let stage = std::env::var("JIUDOWN_RUNTIME_PHASE").unwrap();
        let (tx, rx) = mpsc::channel();
        let mut config = Config {
            scrape_with_scrapling: stage == "scrape",
            ..Config::default()
        };
        config.web_scraping.enabled = stage == "scrape";
        config.web_scraping.dynamic = false;
        let core = Core::new(tx, config);
        assert!(core.core_available());
        assert_eq!(
            crate::scrape::available(),
            std::env::var_os("JIUDOWN_RUNTIME_SCRAPE").is_some()
        );
        if stage == "ffmpeg" {
            for executable in ["ffprobe.exe", "ffmpeg.exe"] {
                let path = prepare(&crate::paths::bin().join(executable)).unwrap();
                let mut command = crate::process::command(&path);
                command.arg("-version");
                let output =
                    crate::process::capture(command, None, Duration::from_secs(10), 8192).unwrap();
                assert!(output.status.success());
                assert!(
                    output
                        .stdout
                        .starts_with(executable.trim_end_matches(".exe").as_bytes())
                );
            }
            return;
        }
        let mut link = Link::new(std::env::var("JIUDOWN_RUNTIME_URL").unwrap(), 0);
        if stage == "torrent" {
            link.torrent_file = Some(crate::paths::root().join("fixture.torrent"));
        }
        core.resolve(&link);
        match (
            stage.as_str(),
            rx.recv_timeout(Duration::from_secs(30)).unwrap(),
        ) {
            ("torrent", Event::TorrentResolved(_, Ok((_, manifest)))) => {
                assert_eq!(manifest.files[0].size, 4);
            }
            ("scrape", Event::PageResolved(_, Ok(manifest))) => {
                assert!(
                    manifest
                        .resources
                        .iter()
                        .any(|item| item.url.ends_with("/report.pdf"))
                );
            }
            ("extractor", Event::Resolved(_, Ok(_))) => {}
            ("file", Event::FileResolved(_, resource, detected)) => {
                link.page_resource = Some(resource);
                link.detected_file = detected;
                core.start(&Task::new(link));
                loop {
                    let Event::Progress(_, patch) =
                        rx.recv_timeout(Duration::from_secs(10)).unwrap()
                    else {
                        continue;
                    };
                    match patch.state {
                        Some(State::Done) => {
                            assert_eq!(
                                fs::read(patch.output.unwrap()).unwrap(),
                                b"%PDF-1.4\nfixture\n"
                            );
                            break;
                        }
                        Some(State::Failed) => panic!("{:?}", patch.error),
                        _ => {}
                    }
                }
            }
            (
                _,
                Event::Resolved(_, Err(error))
                | Event::TorrentResolved(_, Err(error))
                | Event::PageResolved(_, Err(error)),
            ) => {
                panic!("{stage}: {error}");
            }
            _ => panic!("unexpected portable task result for {stage}"),
        }
    }
}
