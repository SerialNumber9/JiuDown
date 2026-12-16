use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tempfile::NamedTempFile;

use crate::paths;

pub fn storage_protection() -> &'static str {
    #[cfg(windows)]
    {
        "dpapi"
    }
    #[cfg(not(windows))]
    {
        "file-0600"
    }
}

pub fn normalize_site_domain(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_start_matches('.').to_ascii_lowercase();
    let host = if trimmed.contains("://") {
        url::Url::parse(&trimmed)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .unwrap_or(trimmed)
    } else {
        trimmed.split('/').next().unwrap_or("").to_owned()
    };
    let host = host.trim_end_matches('.').to_owned();
    if host.is_empty()
        || host.len() > 128
        || !host.contains('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        || host.contains("..")
    {
        return Err(format!("无效的站点域名：{raw}"));
    }
    Ok(host)
}

pub fn cookies_dir() -> PathBuf {
    paths::data().join("cookies")
}

pub fn site_cookie_path(domain: &str) -> Result<PathBuf, String> {
    let norm = normalize_site_domain(domain)?;
    #[cfg(windows)]
    {
        Ok(cookies_dir().join(format!("{norm}.dpapi")))
    }
    #[cfg(not(windows))]
    {
        Ok(cookies_dir().join(format!("{norm}.txt")))
    }
}

#[cfg(windows)]
fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 加密失败：{e}"))?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let result = slice.to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(output.pbData as _)));
        Ok(result)
    }
}

#[cfg(windows)]
fn unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 解密失败：{e}"))?;
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let result = slice.to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(output.pbData as _)));
        Ok(result)
    }
}

fn count_netscape_cookies(text: &str) -> usize {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && (!line.starts_with('#') || line.starts_with("#HttpOnly_"))
                && line.split('\t').count() >= 7
        })
        .count()
}

pub fn save_site_cookies(domain: &str, netscape_text: &str) -> Result<usize, String> {
    let norm = normalize_site_domain(domain)?;
    let count = count_netscape_cookies(netscape_text);
    if count == 0 {
        return Err(format!("未在提交的数据中找到有效的 {norm} Netscape Cookie"));
    }
    let path = site_cookie_path(&norm)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        let encrypted = protect_bytes(netscape_text.as_bytes())?;
        std::fs::write(&path, encrypted).map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| e.to_string())?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("设置凭据文件 0600 权限失败：{e}"))?;
        file.write_all(netscape_text.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(count)
}

pub fn load_site_cookies_netscape(domain: &str) -> Option<String> {
    let norm = normalize_site_domain(domain).ok()?;
    // Try exact domain first, then parent registrable domain (e.g. www.bilibili.com -> bilibili.com)
    let mut candidates = vec![norm.clone()];
    let parts: Vec<&str> = norm.split('.').collect();
    if parts.len() > 2 {
        candidates.push(parts[parts.len() - 2..].join("."));
    }
    for cand in candidates {
        let Ok(path) = site_cookie_path(&cand) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        #[cfg(windows)]
        {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(plain) = unprotect_bytes(&bytes) {
                    if let Ok(text) = String::from_utf8(plain) {
                        if count_netscape_cookies(&text) > 0 {
                            return Some(text);
                        }
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if count_netscape_cookies(&text) > 0 {
                    return Some(text);
                }
            }
        }
    }
    None
}

/// Writes decrypted Netscape cookies for `url` into a short-lived temp file (auto-deleted on drop).
pub fn temp_cookie_file_for_url(url: &str) -> Option<NamedTempFile> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let text = load_site_cookies_netscape(host)?;
    let mut tmp = NamedTempFile::new().ok()?;
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o600));
    }
    tmp.write_all(text.as_bytes()).ok()?;
    tmp.flush().ok()?;
    Some(tmp)
}

pub fn clear_site_cookies(domain: Option<&str>) -> Result<Vec<String>, String> {
    let mut cleared = Vec::new();
    if let Some(site) = domain {
        let norm = normalize_site_domain(site)?;
        let path = site_cookie_path(&norm)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("删除 {norm} 凭据文件失败：{e}"))?;
            cleared.push(norm);
        }
        return Ok(cleared);
    }
    let dir = cookies_dir();
    if !dir.is_dir() {
        return Ok(cleared);
    }
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_file() {
            std::fs::remove_file(&path)
                .map_err(|e| format!("删除凭据文件 {} 失败：{e}", path.display()))?;
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                cleared.push(stem.to_owned());
            }
        }
    }
    Ok(cleared)
}

pub fn list_authorized_sites() -> Vec<String> {
    let dir = cookies_dir();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut sites: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension().and_then(|s| s.to_str())?;
            #[cfg(windows)]
            let ok_ext = ext.eq_ignore_ascii_case("dpapi");
            #[cfg(not(windows))]
            let ok_ext = ext.eq_ignore_ascii_case("txt");
            if ok_ext {
                p.file_stem().and_then(|s| s.to_str()).map(str::to_owned)
            } else {
                None
            }
        })
        .collect();
    sites.sort();
    sites
}

fn is_allowed_bridge_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let rest = trimmed
        .strip_prefix("chrome-extension://")
        .or_else(|| trimmed.strip_prefix("extension://"));
    let Some(host) = rest else {
        return false;
    };
    !host.is_empty() && !host.contains('/') && !host.contains('\r') && !host.contains('\n')
}

fn challenge_proof(token: &str, nonce: &str) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(token.as_bytes());
    ctx.update(b":");
    ctx.update(nonce.as_bytes());
    let digest = ctx.finish();
    let mut out = String::with_capacity(64);
    for b in digest.as_ref() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub struct AuthSyncResult {
    pub site: String,
    pub imported: usize,
    pub path: PathBuf,
}

pub fn listen_auth_bridge(
    port: u16,
    expected_token: &str,
    default_site: Option<&str>,
    timeout_secs: u64,
) -> Result<AuthSyncResult, String> {
    let expected_token = expected_token.trim();
    if expected_token.len() < 8 {
        return Err("安全要求：必须提供至少 8 位的一次性配对 Token".to_owned());
    }

    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("无法监听 127.0.0.1:{port}：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败：{e}"))?;

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(5));
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_length = 0usize;
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            raw.extend_from_slice(&buf[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                    header_end = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&raw[..pos]);
                                    for line in head.lines().skip(1) {
                                        if let Some((k, v)) = line.split_once(':') {
                                            if k.trim().eq_ignore_ascii_case("content-length") {
                                                content_length = v.trim().parse().unwrap_or(0);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(end) = header_end {
                                if raw.len() >= end + content_length {
                                    break;
                                }
                            }
                            if raw.len() > 2 * 1024 * 1024 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }

                let Some(end) = header_end else {
                    continue;
                };
                let head_str = String::from_utf8_lossy(&raw[..end - 4]);
                let first_line = head_str.lines().next().unwrap_or("");

                let mut origin_header: Option<&str> = None;
                let mut provided_token = "";
                let mut challenge_nonce = "";
                let mut site_header = "";
                for line in head_str.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        let key = k.trim();
                        if key.eq_ignore_ascii_case("origin") {
                            origin_header = Some(v.trim());
                        } else if key.eq_ignore_ascii_case("x-jiudown-token") {
                            provided_token = v.trim();
                        } else if key.eq_ignore_ascii_case("x-jiudown-challenge") {
                            challenge_nonce = v.trim();
                        } else if key.eq_ignore_ascii_case("x-jiudown-site") {
                            site_header = v.trim();
                        }
                    }
                }

                let cors_header = match origin_header {
                    Some(origin) if is_allowed_bridge_origin(origin) => format!(
                        "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-JiuDown-Token, X-JiuDown-Challenge, X-JiuDown-Site\r\nConnection: close\r\n"
                    ),
                    _ => {
                        let msg = "Forbidden origin (browser extension origin required)";
                        let resp = format!(
                            "HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{msg}",
                            msg.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        continue;
                    }
                };

                if first_line.starts_with("OPTIONS ") {
                    let resp = format!("HTTP/1.1 204 No Content\r\n{cors_header}\r\n");
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }
                if first_line.starts_with("GET /auth/verify")
                    || first_line.starts_with("GET /x-auth/verify")
                {
                    if challenge_nonce.len() < 8 || challenge_nonce.len() > 128 {
                        let msg = "Invalid X-JiuDown-Challenge";
                        let resp = format!(
                            "HTTP/1.1 400 Bad Request\r\n{cors_header}Content-Length: {}\r\n\r\n{msg}",
                            msg.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        continue;
                    }
                    let proof = challenge_proof(expected_token, challenge_nonce);
                    let msg = format!("{{\"ok\":true,\"proof\":\"{proof}\"}}");
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\n{cors_header}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{msg}",
                        msg.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }
                if !(first_line.starts_with("POST /auth") || first_line.starts_with("POST /x-auth"))
                {
                    let resp = format!(
                        "HTTP/1.1 404 Not Found\r\n{cors_header}Content-Length: 9\r\n\r\nNot Found"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }
                if provided_token != expected_token {
                    let msg = "Invalid X-JiuDown-Token";
                    let resp = format!(
                        "HTTP/1.1 403 Forbidden\r\n{cors_header}Content-Length: {}\r\n\r\n{msg}",
                        msg.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }

                let target_site_raw = if !site_header.is_empty() {
                    site_header
                } else if let Some(s) = default_site {
                    s
                } else {
                    "x.com"
                };
                let site = match normalize_site_domain(target_site_raw) {
                    Ok(s) => s,
                    Err(err) => {
                        let resp = format!(
                            "HTTP/1.1 400 Bad Request\r\n{cors_header}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{err}",
                            err.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        continue;
                    }
                };

                let body_bytes = &raw[end..raw.len().min(end + content_length)];
                let body = String::from_utf8_lossy(body_bytes);
                match save_site_cookies(&site, &body) {
                    Ok(count) => {
                        let protection = storage_protection();
                        let msg = format!(
                            "{{\"ok\":true,\"site\":\"{site}\",\"imported\":{count},\"storage\":\"{protection}\"}}"
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\n{cors_header}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{msg}",
                            msg.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let path = site_cookie_path(&site).unwrap_or_else(|_| Path::new("").to_path_buf());
                        return Ok(AuthSyncResult {
                            site,
                            imported: count,
                            path,
                        });
                    }
                    Err(err) => {
                        let resp = format!(
                            "HTTP/1.1 400 Bad Request\r\n{cors_header}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{err}",
                            err.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(err) => return Err(format!("本地接收监听出错：{err}")),
        }
    }
    Err(format!("等待浏览器插件同步超时（{timeout_secs} 秒）"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_site_domain_validates_and_cleans() {
        assert_eq!(normalize_site_domain("music.163.com").unwrap(), "music.163.com");
        assert_eq!(normalize_site_domain("https://music.163.com/song?id=1").unwrap(), "music.163.com");
        assert_eq!(normalize_site_domain(".x.com").unwrap(), "x.com");
        assert!(normalize_site_domain("../etc/passwd").is_err());
        assert!(normalize_site_domain("localhost").is_err());
        assert!(normalize_site_domain("").is_err());
    }

    #[test]
    fn challenge_proof_is_deterministic_sha256() {
        let p1 = challenge_proof("my-secret-token", "12345678");
        let p2 = challenge_proof("my-secret-token", "12345678");
        let p3 = challenge_proof("other-token", "12345678");
        assert_eq!(p1.len(), 64);
        assert_eq!(p1, p2);
        assert_ne!(p1, p3);
    }
}
