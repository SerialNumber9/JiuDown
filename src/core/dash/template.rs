use roxmltree::Node;
use url::Url;

use super::manifest::{child, children};
use crate::core::segments::{Part, Track, resource_url};

pub(super) const MAX_PARTS: usize = 20_000;
pub(super) const MAX_PLAN_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct AddressTemplate {
    initialization: Pattern,
    media: Pattern,
    runs: Vec<Run>,
    start_number: u64,
    count: usize,
}

struct Run {
    time: u64,
    step: u64,
    count: usize,
}

impl AddressTemplate {
    pub(super) fn parse(nodes: &[Node<'_, '_>], period_ns: Option<u64>) -> Result<Self, String> {
        let attr = |name| nodes.iter().rev().find_map(|node| node.attribute(name));
        let initialization = Pattern::parse(attr("initialization").ok_or("DASH 缺少初始化模板")?)?;
        let media = Pattern::parse(attr("media").ok_or("DASH 缺少分片模板")?)?;
        if attr("presentationTimeOffset").is_some_and(|offset| offset != "0")
            || attr("endNumber").is_some()
            || !media
                .0
                .iter()
                .any(|token| matches!(token, Token::Number(_) | Token::Time(_)))
            || initialization
                .0
                .iter()
                .any(|token| matches!(token, Token::Number(_) | Token::Time(_)))
        {
            return Err("DASH 使用需要兼容处理的时间偏移或分片地址".to_owned());
        }
        let timescale = positive(attr("timescale").unwrap_or("1"))?;
        let start_number = attr("startNumber")
            .unwrap_or("1")
            .parse::<u64>()
            .map_err(|_| "无效 DASH 初始分片编号")?;
        let period = period_ns
            .map(|ns| (u128::from(ns) * u128::from(timescale)).div_ceil(1_000_000_000))
            .map(u64::try_from)
            .transpose()
            .map_err(|_| "DASH 时长过大")?;
        let timeline = nodes
            .iter()
            .rev()
            .find_map(|node| child(*node, "SegmentTimeline"));
        let runs = if let Some(timeline) = timeline {
            if attr("duration").is_some() {
                return Err("DASH 同时声明固定时长和分片时间表".to_owned());
            }
            timeline_runs(timeline, period)?
        } else {
            let step = positive(attr("duration").ok_or("DASH 缺少分片时长")?)?;
            let length = period.ok_or("DASH 缺少点播时长")?;
            vec![Run {
                time: 0,
                step,
                count: part_count(length.div_ceil(step))?,
            }]
        };
        let count = runs.iter().map(|run| run.count).sum::<usize>();
        if count == 0 || count > MAX_PARTS || start_number.checked_add(count as u64 - 1).is_none() {
            return Err("DASH 分片数量或编号超出限制".to_owned());
        }
        Ok(Self {
            initialization,
            media,
            runs,
            start_number,
            count,
        })
    }

    pub(super) fn track(&self, base: &Url, id: &str, bandwidth: u64) -> Result<Track, String> {
        let mut budget = MAX_PLAN_BYTES;
        let mut make_part = |relative: String| {
            let part = Part {
                url: resource_url(base, &relative)?,
                range: None,
            };
            spend_part(&mut budget, &part)?;
            Ok::<_, String>(part)
        };
        let initialization = make_part(self.initialization.expand(id, bandwidth, 0, 0))?;
        let mut segments = Vec::with_capacity(self.count);
        for run in &self.runs {
            for i in 0..run.count as u64 {
                let time = run
                    .time
                    .checked_add(i.checked_mul(run.step).ok_or("DASH 分片时间溢出")?)
                    .ok_or("DASH 分片时间溢出")?;
                segments.push(make_part(self.media.expand(
                    id,
                    bandwidth,
                    self.start_number + segments.len() as u64,
                    time,
                ))?);
            }
        }
        Ok(Track {
            initialization: Some(initialization),
            segments,
            source: None,
            protection: None,
        })
    }

    pub(super) fn validate(&self, base: &Url, id: &str, bandwidth: u64) -> Result<(), String> {
        resource_url(base, &self.initialization.expand(id, bandwidth, 0, 0))?;
        resource_url(
            base,
            &self.media.expand(id, bandwidth, self.start_number, 0),
        )?;
        Ok(())
    }

    pub(super) fn estimated_bytes(&self) -> usize {
        self.runs.len() * std::mem::size_of::<Run>()
            + self.initialization.estimated_bytes()
            + self.media.estimated_bytes()
    }
}

fn timeline_runs(timeline: Node<'_, '_>, period: Option<u64>) -> Result<Vec<Run>, String> {
    let mut entries = children(timeline, "S").peekable();
    let mut runs = Vec::new();
    let mut cursor = 0u64;
    let mut count = 0;
    while let Some(entry) = entries.next() {
        if entry.attribute("n").is_some() || entry.attribute("k").is_some() {
            return Err("DASH 使用扩展分片编号".to_owned());
        }
        let time = number(entry, "t")?.unwrap_or(cursor);
        if time != cursor {
            return Err("DASH 使用非连续或非零起点的时间表".to_owned());
        }
        let step = positive(entry.attribute("d").ok_or("DASH 时间表缺少时长")?)?;
        let repeat = entry
            .attribute("r")
            .unwrap_or("0")
            .parse::<i64>()
            .map_err(|_| "无效 DASH 重复次数")?;
        let parts = if repeat == -1 {
            let boundary = if let Some(entry) = entries.peek() {
                number(*entry, "t")?.ok_or("DASH 重复分片后缺少明确的起点")?
            } else {
                period.ok_or("DASH 重复分片缺少可确定的结束时间")?
            };
            let length = boundary.checked_sub(time).ok_or("无效 DASH 重复区间")?;
            part_count(length.div_ceil(step))?
        } else {
            let repeat = u64::try_from(repeat).map_err(|_| "无效 DASH 重复次数")?;
            part_count(repeat + 1)?
        };
        count += parts;
        if count > MAX_PARTS {
            return Err("DASH 分片数量超出限制".to_owned());
        }
        cursor = step
            .checked_mul(parts as u64)
            .and_then(|duration| time.checked_add(duration))
            .ok_or("DASH 分片时间溢出")?;
        runs.push(Run {
            time,
            step,
            count: parts,
        });
    }
    Ok(runs)
}

fn number(node: Node<'_, '_>, name: &str) -> Result<Option<u64>, String> {
    node.attribute(name)
        .map(str::parse)
        .transpose()
        .map_err(|_| "DASH 时间表含无效数值".to_owned())
}

fn positive(value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| "无效 DASH 时间参数".to_owned())
}

fn part_count(count: u64) -> Result<usize, String> {
    if (1..=MAX_PARTS as u64).contains(&count) {
        Ok(count as usize)
    } else {
        Err("DASH 分片数量超出限制".to_owned())
    }
}

pub(super) fn spend(budget: &mut usize, bytes: usize) -> Result<(), String> {
    *budget = budget
        .checked_sub(bytes)
        .ok_or("DASH 分片计划超过内存上限")?;
    Ok(())
}

pub(super) fn spend_part(budget: &mut usize, part: &Part) -> Result<(), String> {
    spend(
        budget,
        std::mem::size_of::<Part>() + part.url.as_str().len(),
    )
}

struct Pattern(Vec<Token>);

enum Token {
    Literal(String),
    Representation,
    Number(usize),
    Time(usize),
    Bandwidth(usize),
}

impl Pattern {
    fn estimated_bytes(&self) -> usize {
        self.0.len() * std::mem::size_of::<Token>()
            + self
                .0
                .iter()
                .filter_map(|token| match token {
                    Token::Literal(text) => Some(text.len()),
                    _ => None,
                })
                .sum::<usize>()
    }

    fn parse(mut input: &str) -> Result<Self, String> {
        if input.is_empty() || input.len() > 4096 {
            return Err("DASH 分片模板长度无效".to_owned());
        }
        let mut tokens = Vec::new();
        while let Some((text, rest)) = input.split_once('$') {
            if !text.is_empty() {
                tokens.push(Token::Literal(text.to_owned()));
            }
            let (slot, next) = rest.split_once('$').ok_or("DASH 分片模板标记未闭合")?;
            input = next;
            let (key, width) = if let Some((key, spec)) = slot.split_once('%') {
                let width = spec
                    .strip_prefix('0')
                    .and_then(|value| value.strip_suffix('d'))
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|width| (1..=20).contains(width))
                    .ok_or("DASH 分片模板含无效格式")?;
                (key, width)
            } else {
                (slot, 0)
            };
            tokens.push(match key {
                "" if width == 0 => Token::Literal("$".to_owned()),
                "RepresentationID" if width == 0 => Token::Representation,
                "Number" => Token::Number(width),
                "Time" => Token::Time(width),
                "Bandwidth" => Token::Bandwidth(width),
                _ => return Err("DASH 分片模板含未支持的参数".to_owned()),
            });
        }
        if !input.is_empty() {
            tokens.push(Token::Literal(input.to_owned()));
        }
        Ok(Self(tokens))
    }

    fn expand(&self, id: &str, bandwidth: u64, number: u64, time: u64) -> String {
        use std::fmt::Write;
        let mut value = String::new();
        for token in &self.0 {
            let (number, width) = match token {
                Token::Literal(text) => {
                    value.push_str(text);
                    continue;
                }
                Token::Representation => {
                    value.push_str(id);
                    continue;
                }
                Token::Number(width) => (number, width),
                Token::Time(width) => (time, width),
                Token::Bandwidth(width) => (bandwidth, width),
            };
            write!(value, "{number:0width$}", width = *width).expect("writing to a string");
        }
        value
    }
}
