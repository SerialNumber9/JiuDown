use super::{Event, TaskPatch, empty_patch, worker_command};
use crate::{matroska, model::Link};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::Sender,
};

pub(super) fn convert_output(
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
    let mut command = worker_command(&crate::runtime::prepare(ffmpeg)?);
    command.arg("-y").arg("-i").arg(input);
    output_codecs(&mut command, link);
    run_conversion(command, &target)?;
    let _ = fs::remove_file(input);
    let _ = tx.send(Event::Progress(
        id.to_owned(),
        TaskPatch {
            progress: Some(1.0),
            ..empty_patch()
        },
    ));
    Ok(target)
}

pub(super) fn mux_tracks(
    ffmpeg: &Path,
    video: Option<&Path>,
    audio: Option<&Path>,
    target: &Path,
    link: &Link,
    shared_timestamps: bool,
) -> Result<(), String> {
    let mut command = worker_command(&crate::runtime::prepare(ffmpeg)?);
    command.args(["-nostdin", "-y"]);
    let preserve_offset = shared_timestamps && video.is_some() && audio.is_some();
    if preserve_offset {
        command.arg("-copyts");
    }
    for input in [video, audio].into_iter().flatten() {
        let container = if input.extension().is_some_and(|extension| extension == "ts") {
            "mpegts"
        } else {
            "mov"
        };
        command
            .args(["-protocol_whitelist", "file", "-f", container, "-i"])
            .arg(input);
    }
    if video.is_some() {
        command.args(["-map", "0:v:0"]);
    }
    if audio.is_some() {
        command.args(["-map", if video.is_some() { "1:a:0" } else { "0:a:0" }]);
    }
    if preserve_offset {
        command.args(["-avoid_negative_ts", "make_zero"]);
    }
    output_codecs(&mut command, link);
    run_conversion(command, target)
}

pub(super) fn convert_audio(
    source: &Path,
    target: &Path,
    ffmpeg: &Path,
    link: &Link,
    demuxer: &'static str,
    mp3_channels: Option<u16>,
) -> Result<(), String> {
    let mut command = worker_command(&crate::runtime::prepare(ffmpeg)?);
    command
        .args([
            "-nostdin",
            "-y",
            "-protocol_whitelist",
            "file",
            "-f",
            demuxer,
            "-i",
        ])
        .arg(source)
        .args(["-map", "0:a:0"]);
    if link.format() == "mp3" && mp3_channels == Some(if link.channel_index == 0 { 1 } else { 2 }) {
        // Let the MP3 muxer write a seek table for a variable-bitrate stream.
        command.args(["-c:a", "copy"]);
    } else if link.audio() {
        output_codecs(&mut command, link);
    } else {
        let copy = matches!(demuxer, "aac" | "mp3") || (demuxer == "mov" && link.format() == "mp4");
        command.args(["-c:a", if copy { "copy" } else { "aac" }]);
    }
    run_conversion(command, target)
}

pub(super) fn convert_matroska(
    input: &Path,
    target: &Path,
    ffmpeg: &Path,
    link: &Link,
    source: matroska::Source,
) -> Result<(), String> {
    let mut command = worker_command(&crate::runtime::prepare(ffmpeg)?);
    command
        .args([
            "-nostdin",
            "-y",
            "-protocol_whitelist",
            "file",
            "-f",
            "matroska",
            "-i",
        ])
        .arg(input);
    if link.audio() {
        command.args(["-map", "0:a:0"]);
        output_codecs(&mut command, link);
    } else {
        command.args(["-map", "0:v:0", "-map", "0:a:0?"]);
        if source.avc {
            command.args(["-c:v", "copy"]);
        } else {
            command.args([
                "-c:v", "libx264", "-preset", "fast", "-crf", "19", "-pix_fmt", "yuv420p",
            ]);
        }
        let audio = if matches!(
            source.audio,
            Some(matroska::Audio::Aac | matroska::Audio::Mp3)
        ) {
            "copy"
        } else {
            "aac"
        };
        command.args(["-c:a", audio]);
    }
    run_conversion(command, target)
}

fn output_codecs(command: &mut Command, link: &Link) {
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
}

fn run_conversion(mut command: Command, target: &Path) -> Result<(), String> {
    let status = command
        .arg(target)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() || !target.is_file() {
        return Err("转换失败".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_remux_uses_zero_reencode_stream_copy() {
        let link = Link::new("https://example.com/master.m3u8".to_owned(), 0);
        let mut command = Command::new("ffmpeg");
        output_codecs(&mut command, &link);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["-c", "copy"]);
    }

    #[test]
    fn audio_extraction_sets_expected_encoder() {
        let link = Link::new("https://example.com/master.m3u8".to_owned(), 2);
        let mut command = Command::new("ffmpeg");
        output_codecs(&mut command, &link);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["-vn", "-c:a", "libmp3lame", "-ac", "2"]);
    }
}
