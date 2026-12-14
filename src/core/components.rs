use super::client;
use crate::{
    model::{Config, MAX_COMPONENT_BYTES},
    paths,
};
#[cfg(test)]
use std::process::Command;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const FFMPEG_URL: &str = "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl-shared.zip";

pub(super) fn install_components(root: &Path, config: &Config) -> Result<(), String> {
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
    if let Some(max) = max
        && response.content_length().is_some_and(|length| length > max)
    {
        return Err("下载包超过 100 MB".to_owned());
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
    let (_, relative) = name.rsplit_once("/bin/")?;
    if relative.is_empty() || relative.contains('/') || relative.contains('\\') {
        return None;
    }
    Some(relative.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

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
