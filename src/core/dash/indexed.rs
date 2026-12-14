use std::{io::Read, ops::RangeInclusive};

use reqwest::blocking::Client;
use roxmltree::Node;
use url::Url;

use crate::{
    core::segments::{Failure, Part, RangeSource, Track, open_part, resource_url},
    model::Link,
};

use super::{
    manifest::{byte_range, child},
    template::{MAX_PARTS, MAX_PLAN_BYTES, spend_part},
};

const MAX_INDEX_BYTES: u64 = 256 * 1024;
const MAX_IMPLICIT_INIT_BYTES: u64 = 1024 * 1024;

pub(super) struct Indexed {
    initialization: RangeInclusive<u64>,
    index: RangeInclusive<u64>,
    timescale: Option<u32>,
    period_ns: Option<u64>,
}

impl Indexed {
    pub fn new(base: &Url, nodes: &[Node<'_, '_>], period_ns: Option<u64>) -> Result<Self, String> {
        let attr = |name| nodes.iter().rev().find_map(|node| node.attribute(name));
        if attr("presentationTimeOffset").is_some_and(|offset| offset != "0")
            || nodes
                .iter()
                .any(|node| child(*node, "RepresentationIndex").is_some())
        {
            return Err("DASH 的索引使用独立地址或非零时间偏移".to_owned());
        }
        let index = byte_range(attr("indexRange").ok_or("DASH 缺少索引字节范围")?)?;
        let init = nodes
            .iter()
            .rev()
            .find_map(|node| child(*node, "Initialization"));
        let initialization = if let Some(init) = init {
            if let Some(address) = init.attribute("sourceURL")
                && resource_url(base, address)? != *base
            {
                return Err("DASH 索引轨道使用独立的初始化文件".to_owned());
            }
            byte_range(init.attribute("range").ok_or("DASH 缺少初始化字节范围")?)?
        } else {
            let start = *index.start();
            if !(1..=MAX_IMPLICIT_INIT_BYTES).contains(&start) {
                return Err("DASH 索引轨道缺少可确定的初始化范围".to_owned());
            }
            0..=start - 1
        };
        if *initialization.start() != 0
            || initialization.end() >= index.start()
            || index.end() - index.start() >= MAX_INDEX_BYTES
        {
            return Err("DASH 初始化范围或索引范围无效".to_owned());
        }
        let timescale = attr("timescale")
            .map(str::parse::<u32>)
            .transpose()
            .map_err(|_| "DASH 索引时间单位无效")?;
        if timescale == Some(0) {
            return Err("DASH 索引时间单位无效".to_owned());
        }
        Ok(Self {
            initialization,
            index,
            timescale,
            period_ns,
        })
    }

    pub fn track(self, client: &Client, link: &Link, location: Url) -> Result<Track, Failure> {
        let length = self.index.end() - self.index.start() + 1;
        let index = Part {
            url: location,
            range: Some(self.index.clone()),
        };
        let reply = open_part(client, link, &index, None, 0)
            .map_err(|err| Failure::Transfer(format!("读取 DASH 索引：{err}")))?;
        let source = RangeSource::from_reply(&reply).map_err(Failure::Unsupported)?;
        let mut data = Vec::with_capacity(length as usize);
        reply.body.take(length + 1).read_to_end(&mut data)?;
        if data.len() as u64 != length {
            return Err(Failure::Transfer("DASH 索引字节数不符".to_owned()));
        }
        let ranges = self
            .ranges(&data, source.length)
            .map_err(Failure::Unsupported)?;
        let initialization = Some(Part {
            url: source.url.clone(),
            range: Some(self.initialization),
        });
        let mut budget = MAX_PLAN_BYTES;
        let segments = ranges
            .into_iter()
            .map(|range| {
                let part = Part {
                    url: source.url.clone(),
                    range: Some(range),
                };
                spend_part(&mut budget, &part)?;
                Ok(part)
            })
            .collect::<Result<Vec<_>, String>>()
            .map_err(Failure::Unsupported)?;
        Ok(Track {
            initialization,
            segments,
            source: Some(source),
            protection: None,
        })
    }

    fn ranges(&self, bytes: &[u8], total: u64) -> Result<Vec<RangeInclusive<u64>>, String> {
        let mut cursor = Cursor(bytes);
        let length = u64::from(cursor.u32()?);
        if cursor.take::<4>()? != *b"sidx" {
            return Err("DASH 索引不是 SIDX".to_owned());
        }
        let length = if length == 1 { cursor.u64()? } else { length };
        if length != bytes.len() as u64 {
            return Err("DASH 索引范围没有完整覆盖单个 SIDX".to_owned());
        }
        let version = cursor.u32()?;
        let reference_id = cursor.u32()?;
        let timescale = cursor.u32()?;
        if reference_id == 0
            || timescale == 0
            || self.timescale.is_some_and(|declared| declared != timescale)
        {
            return Err("DASH SIDX 时间单位或轨道编号与清单不符".to_owned());
        }
        let (earliest, first_offset) = match version {
            0 => (u64::from(cursor.u32()?), u64::from(cursor.u32()?)),
            0x0100_0000 => (cursor.u64()?, cursor.u64()?),
            _ => return Err("DASH SIDX 版本或标志暂不支持".to_owned()),
        };
        if earliest != 0 {
            return Err("DASH SIDX 使用非零起点".to_owned());
        }
        let count = cursor.u32()?;
        let count = usize::try_from(count).map_err(|_| "DASH SIDX 引用数量无效")?;
        if !(1..=MAX_PARTS).contains(&count) || cursor.0.len() != 12 * count {
            return Err("DASH SIDX 引用数量无效".to_owned());
        }
        let mut start = self
            .index
            .end()
            .checked_add(1)
            .and_then(|end| end.checked_add(first_offset))
            .ok_or("DASH SIDX 首段位置溢出")?;
        let mut ranges = Vec::with_capacity(count);
        let mut time = 0u64;
        for _ in 0..count {
            let size = cursor.u32()?;
            let duration = cursor.u32()?;
            let _access = cursor.u32()?;
            if !(8..=0x7fff_ffff).contains(&size) || duration == 0 {
                return Err("DASH SIDX 使用嵌套索引或无效的媒体范围".to_owned());
            }
            let next = start
                .checked_add(u64::from(size))
                .filter(|end| *end <= total)
                .ok_or("DASH SIDX 媒体范围超出轨道文件")?;
            if self.period_ns.is_none_or(|limit| {
                u128::from(time) * 1_000_000_000 < u128::from(limit) * u128::from(timescale)
            }) {
                ranges.push(start..=next - 1);
            }
            start = next;
            time += u64::from(duration);
        }
        if ranges.is_empty() {
            return Err("DASH SIDX 没有可下载分片".to_owned());
        }
        Ok(ranges)
    }
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let (bytes, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or("DASH SIDX 内容不完整")?;
        self.0 = rest;
        Ok(*bytes)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.take().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.take().map(u64::from_be_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sidx(version: u32, first_offset: u32, reference: u32) -> Vec<u8> {
        let mut bytes = vec![0, 0, 0, 0, b's', b'i', b'd', b'x'];
        let mut fields = vec![version << 24, 1, 1000, 0];
        if version == 1 {
            fields.extend([0, 0]);
        }
        fields.extend([first_offset, 2, reference, 2000, 0, 120, 2000, 0]);
        for value in fields {
            bytes.extend(value.to_be_bytes());
        }
        let length = bytes.len() as u32;
        bytes[..4].copy_from_slice(&length.to_be_bytes());
        bytes
    }

    #[test]
    fn index_ranges_use_box_end_offset_and_period() {
        for version in [0, 1] {
            let bytes = sidx(version, 16, 80);
            let box_end = 100 + bytes.len() as u64;
            let mut index = Indexed {
                initialization: 0..=99,
                index: 100..=box_end - 1,
                timescale: Some(1000),
                period_ns: None,
            };
            let first = box_end + 16;
            let total = first + 80 + 120;
            assert_eq!(
                index.ranges(&bytes, total).unwrap(),
                [first..=first + 79, first + 80..=total - 1]
            );
            index.period_ns = Some(2_000_000_000);
            assert_eq!(
                index.ranges(&bytes, total).unwrap(),
                vec![first..=first + 79]
            );
            assert!(index.ranges(&bytes, total - 1).is_err());
            assert!(index.ranges(&bytes[..bytes.len() - 1], total).is_err());
            assert!(
                index
                    .ranges(&sidx(version, 16, 0x8000_0050), total)
                    .is_err()
            );
        }
    }
}
