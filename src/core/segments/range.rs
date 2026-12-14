use std::time::Duration;

use reqwest::{
    StatusCode,
    blocking::{Client, Response},
    header::{ACCEPT_ENCODING, CONTENT_RANGE, ETAG, IF_MATCH, RANGE},
};
use url::Url;

use crate::{http_asset, model::Link};

use super::Part;

pub(in crate::core) struct RangeSource {
    pub url: Url,
    pub length: u64,
    etag: Option<String>,
}

impl RangeSource {
    pub fn from_reply(reply: &PartReply) -> Result<Self, String> {
        Self::from_response(&reply.body, reply.total)
    }

    pub fn from_response(body: &Response, length: Option<u64>) -> Result<Self, String> {
        Ok(Self {
            url: super::resource_url(body.url(), body.url().as_str())?,
            length: length.ok_or("范围响应缺少文件的完整长度")?,
            etag: http_asset::strong_etag(body).map(str::to_owned),
        })
    }

    fn matches(&self, body: &Response, total: Option<u64>) -> bool {
        self.url == *body.url()
            && total == Some(self.length)
            && self.etag.as_deref().is_none_or(|expected| {
                !body.headers().contains_key(ETAG)
                    || http_asset::strong_etag(body) == Some(expected)
            })
    }
}

pub(in crate::core) struct PartReply {
    pub body: Response,
    pub length: Option<u64>,
    total: Option<u64>,
}

pub(in crate::core) fn open_part(
    client: &Client,
    link: &Link,
    part: &Part,
    source: Option<&RangeSource>,
    limit: u64,
) -> Result<PartReply, String> {
    let mut request = http_asset::with_referer(client.get(part.url.clone()), link)
        .header(ACCEPT_ENCODING, "identity");
    let mut expected = None;
    if let Some(range) = &part.range {
        let length = range
            .end()
            .checked_sub(*range.start())
            .and_then(|size| size.checked_add(1))
            .ok_or("字节范围无效")?;
        let text = format!("{}-{}", range.start(), range.end());
        request = request.header(RANGE, format!("bytes={text}"));
        if let Some(etag) = source.and_then(|source| source.etag.as_deref()) {
            request = request.header(IF_MATCH, etag);
        }
        if limit > 0 {
            let paced = length.div_ceil(limit.saturating_mul(1024));
            request = request.timeout(Duration::from_secs(30u64.saturating_add(paced)));
        }
        expected = Some((text, length, *range.end()));
    }
    let body = request
        .send()
        .map_err(|error| format!("请求失败：{}", error.without_url()))?;
    if source.is_some() && body.status() == StatusCode::PRECONDITION_FAILED {
        return Err("索引对应的轨道已更新".to_owned());
    }
    let body = body
        .error_for_status()
        .map_err(|error| format!("请求失败：{}", error.without_url()))?;
    if !http_asset::identity_encoding(&body) {
        return Err("返回了未请求的内容编码".to_owned());
    }
    let actual_length = body.content_length();
    if let Some((text, length, end)) = expected {
        let total = checked_range(&body, &text, end)?;
        if body.status() != StatusCode::PARTIAL_CONTENT
            || actual_length.is_some_and(|actual| actual != length)
        {
            return Err("返回的字节范围不匹配".to_owned());
        }
        if source.is_some_and(|source| !source.matches(&body, total)) {
            return Err("索引对应的轨道地址、长度或 ETag 已更新".to_owned());
        }
        return Ok(PartReply {
            body,
            length: Some(length),
            total,
        });
    }
    if body.status() != StatusCode::OK {
        return Err("返回非完整响应".to_owned());
    }
    Ok(PartReply {
        body,
        length: actual_length,
        total: actual_length,
    })
}

fn checked_range(body: &Response, expected: &str, end: u64) -> Result<Option<u64>, String> {
    (|| {
        let value = body.headers().get(CONTENT_RANGE)?.to_str().ok()?;
        let (actual, total) = value.strip_prefix("bytes ")?.split_once('/')?;
        if actual != expected {
            return None;
        }
        if total == "*" {
            return Some(None);
        }
        let total = total.parse::<u64>().ok().filter(|total| *total > end)?;
        Some(Some(total))
    })()
    .ok_or_else(|| "返回的字节范围不匹配".to_owned())
}
