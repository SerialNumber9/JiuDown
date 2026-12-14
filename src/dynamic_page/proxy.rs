use std::collections::HashSet;

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use url::Url;

pub(super) struct Auth {
    endpoint: Url,
    username: String,
    credential: String,
    offered: HashSet<String>,
}

impl Auth {
    pub fn answer(&mut self, request: &str, challenge: &Value) -> Value {
        let expected = challenge["source"] == "Proxy"
            && challenge["origin"]
                .as_str()
                .and_then(|origin| Url::parse(origin).ok())
                .is_some_and(|url| {
                    url.scheme() == self.endpoint.scheme()
                        && url.host_str() == self.endpoint.host_str()
                        && url.port_or_known_default() == self.endpoint.port_or_known_default()
                });
        if expected && self.offered.len() < 4096 && self.offered.insert(request.to_owned()) {
            json!({"response": "ProvideCredentials", "username": self.username,
                "password": self.credential})
        } else {
            json!({"response": "CancelAuth"})
        }
    }
}

pub(super) fn prepare(proxy: &str) -> Result<(String, Option<Auth>), String> {
    let proxy = proxy.trim();
    if proxy.is_empty() {
        return Ok(("--no-proxy-server".to_owned(), None));
    }
    let url = if proxy.contains("://") {
        Url::parse(proxy)
    } else {
        Url::parse(&format!("http://{proxy}"))
    }
    .map_err(|_| "无效的浏览器代理地址".to_owned())?;
    let Some(host) = url.host_str() else {
        return Err("浏览器代理缺少主机地址".to_owned());
    };
    if !matches!(url.scheme(), "http" | "https" | "socks4" | "socks5")
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("当前浏览器代理需要兼容抓取组件".to_owned());
    }
    let port = url
        .port()
        .map_or_else(String::new, |port| format!(":{port}"));
    let option = format!("--proxy-server={}://{host}{port}", url.scheme());
    let credential = url.password();
    if url.username().is_empty() && credential.is_none() {
        return Ok((option, None));
    }
    if !matches!(url.scheme(), "http" | "https") {
        return Err("浏览器原生模式仅支持 HTTP 或 HTTPS 代理认证".to_owned());
    }
    let decode = |value: &str| {
        percent_decode_str(value)
            .decode_utf8()
            .map(|value| value.into_owned())
            .map_err(|_| "浏览器代理凭据编码无效".to_owned())
    };
    let auth = Auth {
        username: decode(url.username())?,
        credential: decode(credential.unwrap_or(""))?,
        endpoint: url,
        offered: HashSet::new(),
    };
    Ok((option, Some(auth)))
}
