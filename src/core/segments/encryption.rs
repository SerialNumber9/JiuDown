use std::{
    cell::OnceCell,
    io::{self, Read},
    rc::Rc,
};

use reqwest::{StatusCode, blocking::Client, header::ACCEPT_ENCODING};
use url::Url;

use crate::{http_asset, model::Link};

#[path = "cipher.rs"]
mod platform;
use platform::AesKey;

pub(in crate::core) struct Key {
    url: Url,
    key: OnceCell<AesKey>,
}

impl Key {
    pub(super) fn load(&self, client: &Client, link: &Link) -> Result<&AesKey, String> {
        if let Some(key) = self.key.get() {
            return Ok(key);
        }
        let response = http_asset::with_referer(client.get(self.url.clone()), link)
            .header(ACCEPT_ENCODING, "identity")
            .send()
            .map_err(|error| format!("读取 HLS 密钥失败：{}", error.without_url()))?;
        if response.status() != StatusCode::OK || !http_asset::identity_encoding(&response) {
            return Err(format!("HLS 密钥响应无效（HTTP {}）", response.status()));
        }
        let mut response = response.take(17);
        let mut bytes = [0; 16];
        response
            .read_exact(&mut bytes)
            .map_err(|_| "HLS 密钥长度不等于 16 字节")?;
        if response.read(&mut [0]).map_err(|_| "无法读取 HLS 密钥")? != 0 {
            return Err("HLS 密钥长度不等于 16 字节".to_owned());
        }
        let key = AesKey::new(&bytes).map_err(|error| error.to_string())?;
        Ok(self.key.get_or_init(|| key))
    }

    pub(in crate::core) fn new(url: Url) -> Self {
        Self {
            url,
            key: OnceCell::new(),
        }
    }
}

pub(in crate::core) struct Protection {
    pub initialization: Option<Cipher>,
    pub segments: Vec<Option<Cipher>>,
}

pub(in crate::core) struct Cipher {
    pub key: Rc<Key>,
    pub iv: [u8; 16],
}

pub(super) struct Decrypt<'a, R> {
    input: R,
    key: &'a AesKey,
    iv: [u8; 16],
    ciphertext: &'a mut [u8],
    plaintext: &'a mut [u8],
    pending: Option<[u8; 16]>,
    total: u64,
    expected: Option<u64>,
    position: usize,
    readable: usize,
    finished: bool,
}

impl<'a, R: Read> Decrypt<'a, R> {
    pub(super) fn ciphertext_bytes(&self) -> u64 {
        self.total
    }

    pub(super) fn new(
        input: R,
        key: &'a AesKey,
        iv: &[u8; 16],
        expected: Option<u64>,
        buffers: &'a mut [u8],
    ) -> Self {
        let (ciphertext, plaintext) = buffers.split_at_mut(buffers.len() / 2);
        debug_assert!(ciphertext.len() >= 32 && ciphertext.len().is_multiple_of(16));
        Self {
            input,
            key,
            iv: *iv,
            ciphertext,
            plaintext,
            pending: None,
            total: 0,
            expected,
            position: 0,
            readable: 0,
            finished: false,
        }
    }

    fn fill(&mut self) -> io::Result<()> {
        self.position = 0;
        let mut filled = 0;
        if let Some(last) = self.pending.take() {
            self.ciphertext[..16].copy_from_slice(&last);
            filled = 16;
        }
        while filled < self.ciphertext.len() {
            let read = self.input.read(&mut self.ciphertext[filled..])?;
            if read == 0 {
                break;
            }
            self.total = self.total.checked_add(read as u64).ok_or_else(bad_length)?;
            if self.expected.is_some_and(|length| self.total > length) {
                return Err(bad_length());
            }
            filled += read;
        }
        if filled == self.ciphertext.len() {
            let end = filled - 16;
            self.pending = Some(self.ciphertext[end..filled].try_into().expect("AES block"));
            self.readable =
                self.key
                    .decrypt(&self.ciphertext[..end], self.plaintext, self.iv, false)?;
            self.iv = self.ciphertext[end - 16..end]
                .try_into()
                .expect("AES block");
            return Ok(());
        }
        if filled == 0
            || !filled.is_multiple_of(16)
            || self.expected.is_some_and(|length| self.total != length)
        {
            return Err(bad_length());
        }
        self.finished = true;
        self.readable =
            self.key
                .decrypt(&self.ciphertext[..filled], self.plaintext, self.iv, true)?;
        Ok(())
    }
}

impl<R: Read> Read for Decrypt<'_, R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if self.position == self.readable && !self.finished {
            self.fill()?;
        }
        let count = output.len().min(self.readable - self.position);
        output[..count].copy_from_slice(&self.plaintext[self.position..self.position + count]);
        self.position += count;
        Ok(count)
    }
}

fn bad_length() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "HLS AES-128 密文长度无效或不完整",
    )
}
