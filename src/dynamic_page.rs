mod browser;
mod cdp;
mod proxy;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use url::Url;

use crate::{
    model::{Config, PageManifest},
    resource_type::{http_url, observed_kind},
    static_page,
};

const LIMIT: usize = 501;
const DOM_EVALUATION: &str = "(() => { const html = document.documentElement?.outerHTML ?? ''; return {url: location.href, html: html.length <= 4194304 ? html : null}; })()";

pub fn probe(address: &str, config: &Config) -> Result<PageManifest, String> {
    let destination = http_url(address).ok_or_else(|| "动态网页仅支持 HTTP 或 HTTPS".to_owned())?;
    let mut browser = browser::open(&config.proxy)?;
    let result = discover(&mut browser.cdp, &destination);
    browser.close();
    result
}

#[derive(Clone, Debug)]
pub(crate) struct BrowserCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub expires: f64,
}

pub(crate) fn capture_x_profile(
    address: &str,
    config: &Config,
    cookies: &[BrowserCookie],
) -> Result<(Vec<String>, Vec<String>), String> {
    let destination = http_url(address).ok_or_else(|| "动态网页仅支持 HTTP 或 HTTPS".to_owned())?;
    let mut browser = browser::open(&config.proxy)?;
    let result = discover_x_profile(&mut browser.cdp, &destination, cookies);
    browser.close();
    result
}

struct PooledBrowser {
    browser: browser::Browser,
    proxy: String,
    profile_dir: std::path::PathBuf,
    last_used: Instant,
}

// SAFETY: PooledBrowser is only ever accessed while holding X_BROWSER_POOL;
// its inner Windows Job HANDLE and child process handle are safe to move across threads.
unsafe impl Send for PooledBrowser {}

static X_BROWSER_POOL: std::sync::Mutex<Option<PooledBrowser>> = std::sync::Mutex::new(None);
const X_BROWSER_IDLE_TIMEOUT: Duration = Duration::from_secs(150);
const X_BROWSER_REAPER_INTERVAL: Duration = Duration::from_secs(30);
static X_BROWSER_REAPER_STARTED: std::sync::Once = std::sync::Once::new();

fn is_idle_expired(last_used: Instant, now: Instant, timeout: Duration) -> bool {
    now.saturating_duration_since(last_used) >= timeout
}

fn ensure_x_browser_reaper() {
    X_BROWSER_REAPER_STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("x-browser-reaper".to_owned())
            .spawn(|| loop {
                std::thread::sleep(X_BROWSER_REAPER_INTERVAL);
                let expired = {
                    let mut pool = X_BROWSER_POOL
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let should_reap = pool.as_ref().is_some_and(|pooled| {
                        is_idle_expired(pooled.last_used, Instant::now(), X_BROWSER_IDLE_TIMEOUT)
                    });
                    if should_reap {
                        pool.take()
                    } else {
                        None
                    }
                };
                if let Some(mut pooled) = expired {
                    pooled.browser.close();
                    drop(pooled);
                }
            });
    });
}

#[allow(dead_code)]
pub(crate) fn shutdown_x_browser_pool() {
    let existing = {
        let mut pool = X_BROWSER_POOL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.take()
    };
    if let Some(mut pooled) = existing {
        pooled.browser.close();
        drop(pooled);
    }
}

fn is_browser_alive(cdp: &mut cdp::Connection) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    cdp.call(None, "Browser.getVersion", json!({}), deadline, |_| {})
        .is_ok()
}

#[derive(Clone, Debug)]
pub(crate) struct XGraphqlSeed {
    pub auth_token: String,
    pub ct0: String,
    pub request_url: String,
    pub first_body: String,
}

const X_BLOCKED_URLS: &[&str] = &[
    "*://pbs.twimg.com/*",
    "*://video.twimg.com/*",
    "*://abs.twimg.com/fonts/*",
    "*.woff2",
    "*.woff",
    "*.ttf",
    "*.mp4",
    "*.m4s",
    "*.ts",
];

fn ensure_pooled_x_browser<'a>(
    pool: &'a mut Option<PooledBrowser>,
    config: &Config,
    profile_dir: &std::path::Path,
) -> Result<&'a mut PooledBrowser, String> {
    let reuse = if let Some(pooled) = pool.as_mut() {
        if pooled.proxy == config.proxy
            && pooled.profile_dir == profile_dir
            && is_browser_alive(&mut pooled.browser.cdp)
        {
            true
        } else {
            if let Some(mut old) = pool.take() {
                old.browser.close();
                drop(old);
                std::thread::sleep(Duration::from_millis(250));
            }
            false
        }
    } else {
        false
    };

    if !reuse {
        let browser = browser::open_persistent(&config.proxy, profile_dir, true)?;
        *pool = Some(PooledBrowser {
            browser,
            proxy: config.proxy.clone(),
            profile_dir: profile_dir.to_path_buf(),
            last_used: Instant::now(),
        });
    }

    let logged_in = pool
        .as_mut()
        .is_some_and(|pooled| has_x_auth_cookie(&mut pooled.browser.cdp));
    if !logged_in {
        if let Some(mut old) = pool.take() {
            old.browser.close();
            drop(old);
            std::thread::sleep(Duration::from_millis(250));
        }
        let mut login_browser = browser::open_persistent(&config.proxy, profile_dir, false)?;
        let login_ok = wait_for_x_login(&mut login_browser.cdp)?;
        login_browser.close();
        drop(login_browser);
        if !login_ok {
            return Err("未完成 X 登录，已取消抓取".to_owned());
        }
        std::thread::sleep(Duration::from_millis(250));
        let browser = browser::open_persistent(&config.proxy, profile_dir, true)?;
        *pool = Some(PooledBrowser {
            browser,
            proxy: config.proxy.clone(),
            profile_dir: profile_dir.to_path_buf(),
            last_used: Instant::now(),
        });
    }

    ensure_x_browser_reaper();
    let pooled = pool.as_mut().expect("pooled browser initialized");
    pooled.last_used = Instant::now();
    Ok(pooled)
}

pub(crate) fn capture_x_session_seed(
    media_url: &str,
    config: &Config,
    profile_dir: &std::path::Path,
) -> Result<XGraphqlSeed, String> {
    let destination = http_url(media_url).ok_or_else(|| "无效的 X 主页地址".to_owned())?;
    let mut pool = X_BROWSER_POOL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pooled = ensure_pooled_x_browser(&mut pool, config, profile_dir)?;
    let result = discover_x_seed(&mut pooled.browser.cdp, &destination);
    if result.is_err() && !is_browser_alive(&mut pooled.browser.cdp) {
        if let Some(mut dead) = pool.take() {
            dead.browser.close();
        }
    } else if let Some(pooled) = pool.as_mut() {
        pooled.last_used = Instant::now();
    }
    result
}

fn get_x_session_cookies(cdp: &mut cdp::Connection) -> Option<(String, String)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let resp = cdp
        .call(None, "Storage.getCookies", json!({}), deadline, |_| {})
        .ok()?;
    let cookies = resp["cookies"].as_array()?;
    let mut auth_token = None;
    let mut ct0 = None;
    for c in cookies {
        let Some(domain) = c["domain"].as_str() else {
            continue;
        };
        let bare = domain.trim_start_matches('.');
        if !(crate::routing::host_matches(bare, "x.com")
            || crate::routing::host_matches(bare, "twitter.com"))
        {
            continue;
        }
        let Some(value) = c["value"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        match c["name"].as_str() {
            Some("auth_token") => auth_token = Some(value.to_owned()),
            Some("ct0") => ct0 = Some(value.to_owned()),
            _ => {}
        }
    }
    Some((auth_token?, ct0?))
}

fn is_x_graphql_media_or_tweets(url: &str) -> bool {
    url.contains("/i/api/graphql/") && (url.contains("UserMedia") || url.contains("UserTweets"))
}

fn discover_x_seed(cdp: &mut cdp::Connection, address: &Url) -> Result<XGraphqlSeed, String> {
    let deadline = Instant::now() + Duration::from_secs(25);
    let noop = |_: &Value| {};
    cdp.call(
        None,
        "Browser.setDownloadBehavior",
        json!({"behavior": "deny"}),
        deadline,
        noop,
    )?;
    let target = cdp.call(
        None,
        "Target.createTarget",
        json!({"url": "about:blank"}),
        deadline,
        noop,
    )?;
    let target_id = target["targetId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效页面标识".to_owned())?
        .to_owned();
    let result = discover_x_seed_in_target(cdp, &target_id, address, deadline);
    let _ = cdp.call(
        None,
        "Target.closeTarget",
        json!({"targetId": target_id}),
        Instant::now() + Duration::from_secs(3),
        noop,
    );
    result
}

fn discover_x_seed_in_target(
    cdp: &mut cdp::Connection,
    target_id: &str,
    address: &Url,
    deadline: Instant,
) -> Result<XGraphqlSeed, String> {
    let noop = |_: &Value| {};
    let session = cdp.call(
        None,
        "Target.attachToTarget",
        json!({"targetId": target_id, "flatten": true}),
        deadline,
        noop,
    )?;
    let session = session["sessionId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效会话标识".to_owned())?;
    cdp.enable_proxy_auth(session, deadline)?;
    cdp.observe_frames(session, deadline)?;
    for (name, data) in [
        ("Network.enable", json!({})),
        ("Network.setBlockedURLs", json!({"urls": X_BLOCKED_URLS})),
        ("Page.enable", json!({})),
        ("Page.setLifecycleEventsEnabled", json!({"enabled": true})),
    ] {
        cdp.call(Some(session), name, data, deadline, noop)?;
    }

    #[derive(Default)]
    struct SeedObserver {
        pending: HashMap<String, String>,
        finished: Vec<(String, String)>,
    }
    impl SeedObserver {
        fn record(&mut self, event: &Value, session: &str) {
            if event["sessionId"].as_str() != Some(session) {
                return;
            }
            let params = &event["params"];
            match event["method"].as_str() {
                Some("Network.responseReceived") => {
                    let response = &params["response"];
                    let status = response["status"].as_u64().unwrap_or(0);
                    if (200..300).contains(&status)
                        && let Some(url) = response["url"].as_str()
                        && is_x_graphql_media_or_tweets(url)
                        && let Some(req_id) = params["requestId"].as_str()
                    {
                        self.pending
                            .entry(req_id.to_owned())
                            .or_insert_with(|| url.to_owned());
                    }
                }
                Some("Network.loadingFinished") => {
                    if let Some(req_id) = params["requestId"].as_str()
                        && let Some(url) = self.pending.remove(req_id)
                    {
                        self.finished.push((req_id.to_owned(), url));
                    }
                }
                _ => {}
            }
        }
    }

    let mut observer = SeedObserver::default();
    let nav_deadline = (Instant::now() + Duration::from_secs(18)).min(deadline);
    let navigation = cdp.call(
        Some(session),
        "Page.navigate",
        json!({"url": address.as_str()}),
        nav_deadline,
        |message| observer.record(message, session),
    )?;
    if navigation.get("errorText").is_some() || navigation["isDownload"].as_bool() == Some(true) {
        return Err("浏览器无法打开该 X 主页".to_owned());
    }

    let mut fetched_idx = 0usize;
    let mut captured: Option<(String, String)> = None;
    while captured.is_none() && Instant::now() < deadline {
        while fetched_idx < observer.finished.len() {
            let (req_id, url) = observer.finished[fetched_idx].clone();
            fetched_idx += 1;
            let body_deadline = (Instant::now() + Duration::from_secs(3)).min(deadline);
            if let Ok(body_resp) = cdp.call(
                Some(session),
                "Network.getResponseBody",
                json!({"requestId": req_id}),
                body_deadline,
                |message| observer.record(message, session),
            ) && let Some(body) = body_resp["body"].as_str()
                && !body.is_empty()
            {
                captured = Some((url, body.to_owned()));
                break;
            }
        }
        if captured.is_some() {
            break;
        }
        match cdp.read(deadline) {
            Ok(Some(message)) => observer.record(&message, session),
            Ok(None) => {}
            Err(cdp::Error::Deadline) => break,
            Err(error) => return Err(error.into()),
        }
    }

    let (request_url, first_body) =
        captured.ok_or_else(|| "未能捕获 X GraphQL 时间线请求".to_owned())?;
    let (auth_token, ct0) = get_x_session_cookies(cdp)
        .ok_or_else(|| "未能读取 X 登录凭证 (auth_token / ct0)".to_owned())?;

    Ok(XGraphqlSeed {
        auth_token,
        ct0,
        request_url,
        first_body,
    })
}

pub(crate) fn capture_x_profile_persistent(
    targets: &[&str],
    config: &Config,
    profile_dir: &std::path::Path,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut pool = X_BROWSER_POOL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let urls: Vec<Url> = targets.iter().filter_map(|u| http_url(u)).collect();
    if urls.is_empty() {
        return Err("无效的 X 主页地址".to_owned());
    }

    let pooled = ensure_pooled_x_browser(&mut pool, config, profile_dir)?;
    let mut all_graphql = Vec::new();
    let mut all_dom = Vec::new();
    let mut last_err = None;
    for url in &urls {
        match discover_x_profile(&mut pooled.browser.cdp, url, &[]) {
            Ok((graphql, dom)) => {
                all_graphql.extend(graphql);
                for item in dom {
                    if !all_dom.contains(&item) {
                        all_dom.push(item);
                    }
                }
            }
            Err(err) => last_err = Some(err),
        }
    }
    if last_err.is_some() && !is_browser_alive(&mut pooled.browser.cdp) {
        if let Some(mut dead) = pool.take() {
            dead.browser.close();
        }
    }
    if all_graphql.is_empty() && all_dom.is_empty() {
        if let Some(err) = last_err {
            return Err(err);
        }
    }
    Ok((all_graphql, all_dom))
}

fn has_x_auth_cookie(cdp: &mut cdp::Connection) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    let Ok(resp) = cdp.call(None, "Storage.getCookies", json!({}), deadline, |_| {}) else {
        return false;
    };
    resp["cookies"].as_array().is_some_and(|cookies| {
        cookies.iter().any(|c| {
            c["name"].as_str() == Some("auth_token")
                && c["value"].as_str().is_some_and(|v| !v.is_empty())
                && c["domain"].as_str().is_some_and(|d| {
                    let bare = d.trim_start_matches('.');
                    crate::routing::host_matches(bare, "x.com")
                        || crate::routing::host_matches(bare, "twitter.com")
                })
        })
    })
}

fn wait_for_x_login(cdp: &mut cdp::Connection) -> Result<bool, String> {
    let setup_deadline = Instant::now() + Duration::from_secs(15);
    let noop = |_: &Value| {};
    let target = cdp.call(
        None,
        "Target.createTarget",
        json!({"url": "https://x.com/i/flow/login"}),
        setup_deadline,
        noop,
    )?;
    let _target_id = target["targetId"].as_str().unwrap_or_default();
    let login_deadline = Instant::now() + Duration::from_secs(180);
    while Instant::now() < login_deadline {
        if has_x_auth_cookie(cdp) {
            std::thread::sleep(Duration::from_millis(1200));
            return Ok(true);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(false)
}

const X_DOM_MEDIA_JS: &str = r#"(() => {
    for (const btn of document.querySelectorAll('[data-testid="empty_state_button_text"], [role="button"]')) {
        const text = (btn.innerText || '').trim().toLowerCase();
        if (text === 'yes, view profile' || text === '是，查看个人资料' || text === 'view' || text === '查看') {
            btn.click();
        }
    }
    const urls = new Set();
    for (const img of document.querySelectorAll('img[src*="pbs.twimg.com/media"]')) {
        if (img.src) urls.add(img.src);
    }
    for (const v of document.querySelectorAll('video[src], video source[src]')) {
        if (v.src && v.src.startsWith('http')) urls.add(v.src);
    }
    const height = document.body ? document.body.scrollHeight : 0;
    window.scrollTo(0, height);
    return { height, urls: Array.from(urls) };
})()"#;

fn is_x_graphql_timeline(url: &str) -> bool {
    url.contains("/i/api/graphql/")
        && (url.contains("UserTweets")
            || url.contains("UserMedia")
            || url.contains("UserByScreenName"))
}

fn discover_x_profile(
    cdp: &mut cdp::Connection,
    address: &Url,
    cookies: &[BrowserCookie],
) -> Result<(Vec<String>, Vec<String>), String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let noop = |_: &Value| {};
    cdp.call(
        None,
        "Browser.setDownloadBehavior",
        json!({"behavior": "deny"}),
        deadline,
        noop,
    )?;
    let target = cdp.call(
        None,
        "Target.createTarget",
        json!({"url": "about:blank"}),
        deadline,
        noop,
    )?;
    let target = target["targetId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效页面标识".to_owned())?
        .to_owned();
    let result = discover_x_profile_in_target(cdp, &target, address, cookies, deadline);
    let close_deadline = Instant::now() + Duration::from_secs(3);
    let _ = cdp.call(
        None,
        "Target.closeTarget",
        json!({"targetId": target}),
        close_deadline,
        noop,
    );
    result
}

fn discover_x_profile_in_target(
    cdp: &mut cdp::Connection,
    target: &str,
    address: &Url,
    cookies: &[BrowserCookie],
    deadline: Instant,
) -> Result<(Vec<String>, Vec<String>), String> {
    let noop = |_: &Value| {};
    let session = cdp.call(
        None,
        "Target.attachToTarget",
        json!({"targetId": target, "flatten": true}),
        deadline,
        noop,
    )?;
    let session = session["sessionId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效会话标识".to_owned())?;
    cdp.enable_proxy_auth(session, deadline)?;
    cdp.observe_frames(session, deadline)?;
    for (name, data) in [
        ("Network.enable", json!({})),
        ("Network.setBlockedURLs", json!({"urls": X_BLOCKED_URLS})),
        ("Page.enable", json!({})),
        ("Page.setLifecycleEventsEnabled", json!({"enabled": true})),
    ] {
        cdp.call(Some(session), name, data, deadline, noop)?;
    }

    for cookie in cookies {
        let mut params = json!({
            "name": cookie.name,
            "value": cookie.value,
            "domain": cookie.domain,
            "path": cookie.path,
            "secure": cookie.secure,
        });
        if cookie.expires > 0.0 {
            params["expires"] = json!(cookie.expires);
        }
        let _ = cdp.call(Some(session), "Network.setCookie", params, deadline, noop);
    }

    #[derive(Default)]
    struct XProfileObserver {
        loaded: bool,
        pending_graphql: Vec<String>,
        finished_graphql: Vec<String>,
    }
    impl XProfileObserver {
        fn record(&mut self, event: &Value, session: &str) {
            if event["sessionId"].as_str() != Some(session) {
                return;
            }
            let params = &event["params"];
            match event["method"].as_str() {
                Some("Page.lifecycleEvent") if params["name"] == "load" => {
                    self.loaded = true;
                }
                Some("Network.responseReceived") => {
                    let response = &params["response"];
                    let status = response["status"].as_u64().unwrap_or(0);
                    if (200..300).contains(&status)
                        && let Some(url) = response["url"].as_str()
                        && is_x_graphql_timeline(url)
                        && let Some(req_id) = params["requestId"].as_str()
                        && !self.pending_graphql.iter().any(|id| id == req_id)
                        && !self.finished_graphql.iter().any(|id| id == req_id)
                    {
                        self.pending_graphql.push(req_id.to_owned());
                    }
                }
                Some("Network.loadingFinished") => {
                    if let Some(req_id) = params["requestId"].as_str()
                        && let Some(pos) = self.pending_graphql.iter().position(|id| id == req_id)
                    {
                        let id = self.pending_graphql.remove(pos);
                        self.finished_graphql.push(id);
                    }
                }
                _ => {}
            }
        }
    }

    let mut observer = XProfileObserver::default();
    let nav_deadline = (Instant::now() + Duration::from_secs(18)).min(deadline);
    let navigation = cdp.call(
        Some(session),
        "Page.navigate",
        json!({"url": address.as_str()}),
        nav_deadline,
        |message| observer.record(message, session),
    )?;
    if navigation.get("errorText").is_some() || navigation["isDownload"].as_bool() == Some(true) {
        return Err("浏览器无法打开该 X 主页".to_owned());
    }

    while !observer.loaded && Instant::now() < nav_deadline {
        match cdp.read(nav_deadline) {
            Ok(Some(message)) => observer.record(&message, session),
            Ok(None) => {}
            Err(cdp::Error::Deadline) => break,
            Err(error) => return Err(error.into()),
        }
    }

    // Wait briefly for initial XHR/GraphQL timeline requests to complete (event-driven).
    let initial_settle = (Instant::now() + Duration::from_millis(2000)).min(deadline);
    let mut settle_after: Option<Instant> = None;
    while Instant::now() < initial_settle {
        if !observer.finished_graphql.is_empty() && observer.pending_graphql.is_empty() {
            let target = *settle_after.get_or_insert_with(|| Instant::now() + Duration::from_millis(150));
            if Instant::now() >= target {
                break;
            }
        } else {
            settle_after = None;
        }
        let step_deadline = settle_after.map_or(initial_settle, |t| t.min(initial_settle));
        match cdp.read(step_deadline) {
            Ok(Some(message)) => observer.record(&message, session),
            Ok(None) => {}
            Err(cdp::Error::Deadline) => {
                if settle_after.is_some() {
                    break;
                }
            }
            Err(error) => return Err(error.into()),
        }
    }

    let mut graphql_bodies: Vec<String> = Vec::new();
    let mut fetched_ids: usize = 0;
    let mut dom_urls: Vec<String> = Vec::new();
    let mut last_height: u64 = 0;
    let mut stagnant_rounds: usize = 0;

    for _ in 0..60 {
        if Instant::now() >= deadline {
            break;
        }
        let eval_deadline = (Instant::now() + Duration::from_secs(3)).min(deadline);
        if let Ok(eval) = cdp.call(
            Some(session),
            "Runtime.evaluate",
            json!({"expression": X_DOM_MEDIA_JS, "returnByValue": true}),
            eval_deadline,
            |message| observer.record(message, session),
        ) {
            let value = &eval["result"]["value"];
            if let Some(urls) = value["urls"].as_array() {
                for url in urls.iter().filter_map(Value::as_str) {
                    if !dom_urls.iter().any(|existing| existing == url) {
                        dom_urls.push(url.to_owned());
                    }
                }
            }
            let height = value["height"].as_u64().unwrap_or(0);
            let before_count = observer.finished_graphql.len();
            let scroll_wait = (Instant::now() + Duration::from_millis(1800)).min(deadline);
            let mut scroll_settle: Option<Instant> = None;
            while Instant::now() < scroll_wait {
                if observer.finished_graphql.len() > before_count
                    && observer.pending_graphql.is_empty()
                {
                    let target = *scroll_settle
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(150));
                    if Instant::now() >= target {
                        break;
                    }
                } else {
                    scroll_settle = None;
                }
                let step_deadline = scroll_settle.map_or(scroll_wait, |t| t.min(scroll_wait));
                match cdp.read(step_deadline) {
                    Ok(Some(message)) => observer.record(&message, session),
                    Ok(None) => {}
                    Err(cdp::Error::Deadline) => {
                        if scroll_settle.is_some() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            while fetched_ids < observer.finished_graphql.len() && Instant::now() < deadline {
                let req_id = observer.finished_graphql[fetched_ids].clone();
                fetched_ids += 1;
                let body_deadline = (Instant::now() + Duration::from_secs(3)).min(deadline);
                if let Ok(body_resp) = cdp.call(
                    Some(session),
                    "Network.getResponseBody",
                    json!({"requestId": req_id}),
                    body_deadline,
                    |message| observer.record(message, session),
                ) && let Some(body) = body_resp["body"].as_str()
                    && !body.is_empty()
                {
                    graphql_bodies.push(body.to_owned());
                }
            }
            if height <= last_height
                && observer.finished_graphql.len() == before_count
                && observer.pending_graphql.is_empty()
            {
                stagnant_rounds += 1;
                if stagnant_rounds >= 4 {
                    break;
                }
            } else {
                stagnant_rounds = 0;
                last_height = height;
            }
        } else {
            break;
        }
    }

    Ok((graphql_bodies, dom_urls))
}

fn discover(cdp: &mut cdp::Connection, address: &Url) -> Result<PageManifest, String> {
    let deadline = Instant::now() + Duration::from_secs(24);
    let noop = |_: &Value| {};
    cdp.call(
        None,
        "Browser.setDownloadBehavior",
        json!({"behavior": "deny"}),
        deadline,
        noop,
    )?;
    let target = cdp.call(
        None,
        "Target.createTarget",
        json!({"url": "about:blank"}),
        deadline,
        noop,
    )?;
    let target = target["targetId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效页面标识".to_owned())?;
    let session = cdp.call(
        None,
        "Target.attachToTarget",
        json!({"targetId": target, "flatten": true}),
        deadline,
        noop,
    )?;
    let session = session["sessionId"]
        .as_str()
        .ok_or_else(|| "浏览器返回无效会话标识".to_owned())?;
    cdp.enable_proxy_auth(session, deadline)?;
    cdp.observe_frames(session, deadline)?;
    for (name, data) in [
        ("Network.enable", json!({})),
        ("Network.setBlockedURLs", json!({"urls": X_BLOCKED_URLS})),
        ("Page.enable", json!({})),
        ("Page.setLifecycleEventsEnabled", json!({"enabled": true})),
    ] {
        cdp.call(Some(session), name, data, deadline, noop)?;
    }

    let mut observations = Observations::default();
    let navigation = cdp.call(
        Some(session),
        "Page.navigate",
        json!({"url": address.as_str()}),
        deadline,
        |message| observations.record(message, session),
    )?;
    if navigation.get("errorText").is_some() || navigation["isDownload"].as_bool() == Some(true) {
        return Err("浏览器无法打开这个网页或该网址直接返回下载".to_owned());
    }
    let loader = navigation["loaderId"]
        .as_str()
        .ok_or_else(|| "浏览器未开始网页导航".to_owned())?;
    // Let page scripts settle after navigation without waiting for permanent sockets.
    let loaded = loop {
        if let Some(time) = observations.lifecycle.get(loader) {
            break *time;
        }
        if let Some(message) = cdp.read(deadline)? {
            observations.record(&message, session);
        }
    };
    let settle = loaded + Duration::from_millis(1200);
    while Instant::now() < settle {
        match cdp.read(settle) {
            Ok(Some(message)) => observations.record(&message, session),
            Ok(None) => {}
            Err(cdp::Error::Deadline) => break,
            Err(error) => return Err(error.into()),
        }
    }
    if observations
        .document_status
        .get(loader)
        .is_some_and(|status| *status >= 400)
    {
        return Err(format!(
            "浏览器网页请求失败（HTTP {}）",
            observations.document_status[loader]
        ));
    }
    let result = cdp.call(
        Some(session),
        "Runtime.evaluate",
        json!({"expression": DOM_EVALUATION, "returnByValue": true}),
        Instant::now() + Duration::from_secs(4),
        |message| observations.record(message, session),
    )?;
    let value = &result["result"]["value"];
    let url = value["url"]
        .as_str()
        .and_then(http_url)
        .ok_or_else(|| "浏览器返回无效的最终网页地址".to_owned())?;
    let html = value["html"]
        .as_str()
        .ok_or_else(|| "浏览器网页内容过大或无法读取".to_owned())?;
    if html.len() > 4 * 1024 * 1024 {
        return Err("动态网页超过 4 MiB 上限".to_owned());
    }
    let page = static_page::extract_with_network(
        &url,
        html,
        observations
            .resources
            .iter()
            .map(|(address, kind, referer)| (address.as_str(), *kind, referer.as_deref())),
    );
    if page.resources.is_empty() {
        return Err("动态网页没有发现可下载资源".to_owned());
    }
    Ok(page)
}

#[derive(Default)]
struct Observations {
    lifecycle: HashMap<String, Instant>,
    document_status: HashMap<String, u64>,
    frame_urls: HashMap<String, String>,
    resources: Vec<(String, &'static str, Option<String>)>,
}

impl Observations {
    fn record(&mut self, event: &Value, session: &str) {
        let params = &event["params"];
        match event["method"].as_str() {
            Some("Page.lifecycleEvent")
                if event["sessionId"].as_str() == Some(session)
                    && params["name"] == "load"
                    && self.lifecycle.len() < 128 =>
            {
                if let Some(loader) = params["loaderId"].as_str() {
                    self.lifecycle
                        .entry(loader.to_owned())
                        .or_insert_with(Instant::now);
                }
            }
            Some("Network.requestWillBeSent") if self.frame_urls.len() < 256 => {
                if let Some(frame) = params["frameId"].as_str()
                    && let Some(mut page) = params["documentURL"]
                        .as_str()
                        .filter(|url| url.len() <= 16_384)
                        .and_then(http_url)
                {
                    page.set_fragment(None);
                    self.frame_urls.insert(frame.to_owned(), page.into());
                }
            }
            Some("Network.responseReceived") => self.capture_response(params),
            _ => {}
        }
    }

    fn capture_response(&mut self, params: &Value) {
        let response = &params["response"];
        let status = response["status"].as_u64().unwrap_or(0);
        if params["type"] == "Document"
            && self.document_status.len() < 128
            && let Some(loader) = params["loaderId"].as_str()
        {
            self.document_status.insert(loader.to_owned(), status);
        }
        if !(200..300).contains(&status) || self.resources.len() >= LIMIT {
            return;
        }
        let Some(mut address) = response["url"]
            .as_str()
            .filter(|url| url.len() <= 16_384)
            .and_then(http_url)
        else {
            return;
        };
        address.set_fragment(None);
        let mime = response["mimeType"].as_str().unwrap_or("");
        let attachment = response["headers"].as_object().is_some_and(|headers| {
            headers.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("content-disposition")
                    && value.as_str().is_some_and(|disposition| {
                        disposition
                            .split(';')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .eq_ignore_ascii_case("attachment")
                    })
            })
        });
        let kind = observed_kind(&address, mime, attachment);
        if let Some(kind) = kind
            && !self
                .resources
                .iter()
                .any(|(existing, _, _)| existing == address.as_str())
        {
            let referer = params["frameId"]
                .as_str()
                .and_then(|id| self.frame_urls.get(id))
                .cloned();
            self.resources.push((address.into(), kind, referer));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run tools/verify_dynamic.py with local Edge or Chrome"]
    fn browser_fixture() {
        let url = std::env::var("JIUDOWN_DYNAMIC_URL").expect("fixture URL");
        let config = Config {
            proxy: std::env::var("JIUDOWN_DYNAMIC_PROXY").unwrap_or_default(),
            ..Config::default()
        };
        let page = probe(&url, &config);
        if let Ok(reason) = std::env::var("JIUDOWN_DYNAMIC_EXPECT_ERROR") {
            assert!(page.err().is_some_and(|error| error.contains(&reason)));
            return;
        }
        let page = page.unwrap();
        println!("JIUDOWN_MANIFEST {}", serde_json::to_string(&page).unwrap());
    }

    #[test]
    fn x_browser_idle_expiry() {
        let base = Instant::now();
        let timeout = X_BROWSER_IDLE_TIMEOUT;
        assert!(!is_idle_expired(base, base, timeout));
        assert!(!is_idle_expired(
            base,
            base + timeout - Duration::from_secs(1),
            timeout
        ));
        assert!(is_idle_expired(base, base + timeout, timeout));
        assert!(is_idle_expired(
            base,
            base + timeout + Duration::from_secs(30),
            timeout
        ));
    }
}
