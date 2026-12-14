use m3u8_rs::{AlternativeMedia, AlternativeMediaType, MasterPlaylist, VariantStream};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{core::segments::resource_url, model::Level};

#[derive(Deserialize, Serialize)]
pub(super) struct Selection {
    pub main: String,
    pub audio: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_export: Option<String>,
}

impl Selection {
    pub fn decode(value: &str) -> Result<Self, String> {
        if value.starts_with('{') {
            serde_json::from_str(value).map_err(|_| "无效的 HLS 音视频档位".to_owned())
        } else {
            Ok(Self {
                main: value.to_owned(),
                audio: None,
                audio_export: None,
            })
        }
    }

    fn encode(self) -> Result<String, String> {
        if self.audio.is_some() || self.audio_export.is_some() {
            serde_json::to_string(&self).map_err(|error| error.to_string())
        } else {
            Ok(self.main)
        }
    }
}

pub(super) fn levels(base: &Url, master: MasterPlaylist) -> Result<Vec<Level>, String> {
    if !master.session_key.is_empty()
        || master.variants.len() > 64
        || master.alternatives.len() > 128
    {
        return Err("会话密钥或过多档位需要兼容模式".to_owned());
    }
    let mut video = Vec::new();
    let mut audio_only = None;
    // An ungrouped audio-only variant can serve audio exports from an
    // ungrouped video variant. Named rendition groups keep their own defaults.
    let standalone = master
        .variants
        .iter()
        .filter(|v| {
            !v.is_i_frame
                && v.resolution.is_none()
                && v.video.is_none()
                && v.audio.is_none()
                && audio_codecs(v)
        })
        .max_by_key(|v| v.bandwidth)
        .map(|v| resource_url(base, &v.uri).map(String::from))
        .transpose()?;
    for variant in master
        .variants
        .into_iter()
        .filter(|variant| !variant.is_i_frame)
    {
        if variant.video.is_some() {
            return Err("独立视频组需要兼容模式".to_owned());
        }
        let Some(resolution) = variant.resolution else {
            if !audio_codecs(&variant) {
                return Err("HLS 变体未声明分辨率或独立音频编码".to_owned());
            }
            if audio_only
                .as_ref()
                .is_none_or(|(bandwidth, _)| *bandwidth < variant.bandwidth)
            {
                let selected = select(base, &variant, &master.alternatives)?;
                audio_only = Some((
                    variant.bandwidth,
                    Level {
                        height: 0,
                        label: "原始音轨".to_owned(),
                        selector: selected.encode()?,
                    },
                ));
            }
            continue;
        };
        let height = u32::try_from(resolution.height)
            .ok()
            .filter(|height| *height > 0)
            .ok_or("无效 HLS 分辨率")?;
        let high_fps = variant
            .frame_rate
            .is_some_and(|fps| fps.is_finite() && fps >= 50.0);
        let mut selected = select(base, &variant, &master.alternatives)?;
        if variant.audio.is_none() {
            selected.audio_export.clone_from(&standalone);
        }
        let label = format!("{height}P{}", if high_fps { " 高帧率" } else { "" });
        video.push((
            height,
            high_fps,
            variant.bandwidth,
            Level {
                height,
                label,
                selector: selected.encode()?,
            },
        ));
    }
    if video.is_empty() {
        return Ok(audio_only.into_iter().map(|(_, level)| level).collect());
    }
    video.sort_by_key(|variant| std::cmp::Reverse((variant.0, variant.1, variant.2)));
    video.dedup_by(|left, right| left.3.label == right.3.label);
    Ok(video.into_iter().map(|variant| variant.3).collect())
}

fn select(
    base: &Url,
    variant: &VariantStream,
    alternatives: &[AlternativeMedia],
) -> Result<Selection, String> {
    let main = resource_url(base, &variant.uri)?;
    let audio = if let Some(group) = &variant.audio {
        let matching: Vec<_> = alternatives
            .iter()
            .filter(|track| {
                track.media_type == AlternativeMediaType::Audio && track.group_id == *group
            })
            .collect();
        let preferred = matching.iter().copied().filter(|track| track.default);
        let audio = match preferred.collect::<Vec<_>>().as_slice() {
            [track] => *track,
            [] => {
                let candidates: Vec<_> = matching
                    .iter()
                    .copied()
                    .filter(|track| track.autoselect)
                    .collect();
                match (candidates.as_slice(), matching.as_slice()) {
                    ([track], _) | ([], [track]) => *track,
                    _ => return Err("HLS 音轨组缺失或无法确认默认音轨".to_owned()),
                }
            }
            _ => return Err("HLS 音轨组声明了多个默认音轨".to_owned()),
        };
        audio
            .uri
            .as_deref()
            .map(|uri| resource_url(base, uri))
            .transpose()?
            .filter(|uri| *uri != main)
            .map(String::from)
    } else {
        None
    };
    Ok(Selection {
        main: main.into(),
        audio,
        audio_export: None,
    })
}

fn audio_codecs(variant: &VariantStream) -> bool {
    variant.codecs.as_deref().is_some_and(|value| {
        value.split(',').all(|codec| {
            matches!(
                codec.trim().split('.').next().unwrap_or_default(),
                "mp4a" | "ac-3" | "ec-3" | "opus" | "flac" | "alac"
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(extra: &str) -> MasterPlaylist {
        let text = format!(
            "#EXTM3U\n{extra}#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO=\"main\"\nvideo.m3u8?sig=v%2B1\n"
        );
        m3u8_rs::parse_master_playlist_res(text.as_bytes()).unwrap()
    }

    #[test]
    fn keeps_default_audio_and_legacy_in_band_selectors() {
        let base = Url::parse("https://example.com/signed/master.m3u8").unwrap();
        let alternatives = concat!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"other\",NAME=\"Unrelated\",DEFAULT=YES,URI=\"different.m3u8\"\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"Nondefault\",AUTOSELECT=YES,URI=\"alternative.m3u8\"\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"Default\",DEFAULT=YES,URI=\"audio.m3u8?sig=a%2B1\"\n",
        );
        let selected =
            Selection::decode(&levels(&base, fixture(alternatives)).unwrap()[0].selector).unwrap();
        assert_eq!(
            selected.main,
            "https://example.com/signed/video.m3u8?sig=v%2B1"
        );
        assert_eq!(
            selected.audio.as_deref(),
            Some("https://example.com/signed/audio.m3u8?sig=a%2B1")
        );

        let muxed =
            fixture("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"Embedded\",DEFAULT=YES\n");
        let level = levels(&base, muxed).unwrap().remove(0);
        assert_eq!(level.selector, selected.main);
        assert!(Selection::decode(&level.selector).unwrap().audio.is_none());
    }

    #[test]
    fn rejects_audio_group_without_deterministic_default() {
        let base = Url::parse("https://example.com/master.m3u8").unwrap();
        let alternatives = concat!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"English\",AUTOSELECT=YES,URI=\"en.m3u8\"\n",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"French\",AUTOSELECT=YES,URI=\"fr.m3u8\"\n",
        );
        assert!(levels(&base, fixture(alternatives)).is_err());
    }

    #[test]
    fn standalone_audio_cannot_replace_a_named_in_band_rendition() {
        let base = Url::parse("https://example.com/master.m3u8").unwrap();
        let list = fixture(concat!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"main\",NAME=\"Commentary\",DEFAULT=YES\n",
            "#EXT-X-STREAM-INF:BANDWIDTH=96000,CODECS=\"mp4a.40.2\"\nmusic.m3u8\n",
        ));
        let selected = Selection::decode(&levels(&base, list).unwrap()[0].selector).unwrap();
        assert!(selected.audio.is_none() && selected.audio_export.is_none());
        assert!(
            Selection::decode(r#"{"main":"v","audio":"a"}"#)
                .unwrap()
                .audio_export
                .is_none()
        );
    }
}
