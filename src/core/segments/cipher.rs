use std::io;

#[cfg(windows)]
use windows::Win32::Security::Cryptography::{
    BCRYPT_AES_CBC_ALG_HANDLE, BCRYPT_BLOCK_PADDING, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
    BCryptDecrypt, BCryptDestroyKey, BCryptGenerateSymmetricKey,
};

pub(in crate::core::segments) struct AesKey {
    #[cfg(windows)]
    handle: BCRYPT_KEY_HANDLE,
}

#[cfg(windows)]
impl AesKey {
    pub(super) fn new(bytes: &[u8; 16]) -> io::Result<Self> {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        // CNG owns the key object when no object buffer is provided.
        let status = unsafe {
            BCryptGenerateSymmetricKey(BCRYPT_AES_CBC_ALG_HANDLE, &mut handle, None, bytes, 0)
        };
        if status.is_err() {
            return Err(io::Error::other("无法初始化 HLS AES-128 密钥"));
        }
        Ok(Self { handle })
    }

    pub(super) fn decrypt(
        &self,
        input: &[u8],
        output: &mut [u8],
        mut iv: [u8; 16],
        last: bool,
    ) -> io::Result<usize> {
        let flags = if last {
            BCRYPT_BLOCK_PADDING
        } else {
            BCRYPT_FLAGS(0)
        };
        let mut size = 0;
        // Input, output and the writable IV are separate buffers. The key
        // handle belongs to this object and outlives the call.
        let status = unsafe {
            BCryptDecrypt(
                self.handle,
                Some(input),
                None,
                Some(&mut iv),
                Some(output),
                &mut size,
                flags,
            )
        };
        let size = size as usize;
        let valid_size = if last {
            size < input.len() && size >= input.len().saturating_sub(16)
        } else {
            size == input.len()
        };
        if status.is_err() || !valid_size || size > output.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HLS AES-128 解密或填充校验失败",
            ));
        }
        Ok(size)
    }
}

#[cfg(windows)]
impl Drop for AesKey {
    fn drop(&mut self) {
        // A successful BCryptGenerateSymmetricKey supplies an owned handle.
        let _ = unsafe { BCryptDestroyKey(self.handle) };
    }
}

#[cfg(not(windows))]
impl AesKey {
    pub(super) fn new(_: &[u8; 16]) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "此平台需要兼容模式处理加密 HLS",
        ))
    }

    pub(super) fn decrypt(
        &self,
        _: &[u8],
        _: &mut [u8],
        _: [u8; 16],
        _: bool,
    ) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "此平台需要兼容模式处理加密 HLS",
        ))
    }
}
