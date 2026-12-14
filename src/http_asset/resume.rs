use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

use reqwest::{blocking::Response, header::CONTENT_RANGE};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};

use crate::model::Link;

use super::{identity_encoding, strong_etag, valid_etag};

const RECORD_LIMIT: u64 = 8 * 1024;

pub(super) struct Partial {
    pub bytes: PathBuf,
    record: PathBuf,
    _lock: File,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Validator {
    pub etag: String,
    pub total: u64,
    pub name: String,
    final_url: String,
}

impl Partial {
    pub fn open(folder: &Path, link: &Link) -> Result<Self, String> {
        let referer = link
            .page_resource
            .as_ref()
            .map_or("", |resource| resource.referer.as_str());
        let identity = fingerprint(&[link.url.as_bytes(), referer.as_bytes()]);
        let bytes = folder.join(format!(".{identity}.part"));
        let record = folder.join(format!(".{identity}.resume.json"));
        let lock = lock(&folder.join(format!(".{identity}.lock")))?;
        Ok(Self {
            bytes,
            record,
            _lock: lock,
        })
    }

    pub fn current(&self) -> Option<(Validator, u64)> {
        let offset = self.bytes.metadata().ok()?.len();
        let file = File::open(&self.record).ok()?;
        let mut bytes = Vec::new();
        file.take(RECORD_LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > RECORD_LIMIT {
            return None;
        }
        let record: Validator = serde_json::from_slice(&bytes).ok()?;
        if !valid_etag(&record.etag) || offset == 0 || offset >= record.total {
            return None;
        }
        Some((record, offset))
    }

    pub fn reset(&self, record: Option<&Validator>) -> Result<File, String> {
        self.discard_record()?;
        let file = File::create(&self.bytes).map_err(|error| error.to_string())?;
        if let Some(record) = record {
            let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
            fs::write(&self.record, bytes).map_err(|error| error.to_string())?;
        }
        Ok(file)
    }

    pub fn append_at(&self, offset: u64) -> Result<File, String> {
        let file = OpenOptions::new()
            .append(true)
            .open(&self.bytes)
            .map_err(|error| error.to_string())?;
        if file.metadata().map_err(|error| error.to_string())?.len() != offset {
            return Err("临时文件的位置已改变，请重新尝试".to_owned());
        }
        Ok(file)
    }

    pub fn publish(&self, target: &Path) -> Result<(), String> {
        fs::rename(&self.bytes, target).map_err(|error| error.to_string())?;
        let _ = self.discard_record();
        Ok(())
    }

    pub fn discard(&self) {
        let _ = fs::remove_file(&self.bytes);
        let _ = self.discard_record();
    }

    fn discard_record(&self) -> Result<(), String> {
        match fs::remove_file(&self.record) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl Validator {
    pub fn from_response(response: &Response, name: String) -> Option<Self> {
        let total = response.content_length()?;
        if total == 0 || !identity_encoding(response) {
            return None;
        }
        let etag = strong_etag(response)?.to_owned();
        let final_url = fingerprint(&[response.url().as_str().as_bytes()]);
        Some(Self {
            etag,
            total,
            name,
            final_url,
        })
    }

    pub fn confirmed_length(&self, response: &Response, offset: u64) -> Option<u64> {
        if !identity_encoding(response)
            || strong_etag(response)? != self.etag
            || fingerprint(&[response.url().as_str().as_bytes()]) != self.final_url
        {
            return None;
        }
        let range = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
        let (range, total) = range.strip_prefix("bytes ")?.split_once('/')?;
        let (first, last) = range.split_once('-')?;
        let total: u64 = total.parse().ok()?;
        let first: u64 = first.parse().ok()?;
        let last: u64 = last.parse().ok()?;
        if total != self.total || first != offset || last < first || last >= total {
            return None;
        }
        let length = last - first + 1;
        if response
            .content_length()
            .is_some_and(|actual| actual != length)
        {
            return None;
        }
        Some(length)
    }
}

fn fingerprint(parts: &[&[u8]]) -> String {
    use std::fmt::Write;
    let mut digest = Context::new(&SHA256);
    for part in parts {
        digest.update(&(part.len() as u64).to_be_bytes());
        digest.update(part);
    }
    let mut text = String::with_capacity(64);
    for byte in digest.finish().as_ref() {
        write!(&mut text, "{byte:02x}").expect("writing to String");
    }
    text
}

fn lock(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        options.share_mode(0).custom_flags(DELETE_ON_CLOSE);
    }
    let file = options.open(path).map_err(|error| {
        if matches!(error.raw_os_error(), Some(32 | 33)) {
            "相同链接已有一个文件传输在进行".to_owned()
        } else {
            error.to_string()
        }
    })?;
    #[cfg(not(windows))]
    file.try_lock().map_err(|error| error.to_string())?;
    Ok(file)
}
