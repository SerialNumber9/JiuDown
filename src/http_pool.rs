use std::{
    collections::HashMap,
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

use reqwest::{StatusCode, blocking::Client};

use crate::model::Config;

pub const DEFAULT_POOL_MAX_IDLE_PER_HOST: usize = 16;
pub const DEFAULT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HttpClientOptions {
    pub timeout: Duration,
    pub connect_timeout: Duration,
    pub max_redirects: usize,
    pub referer: bool,
    pub cookie_store: bool,
    pub user_agent: Option<&'static str>,
    pub pool_max_idle_per_host: usize,
    pub pool_idle_timeout: Duration,
}

impl Default for HttpClientOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            max_redirects: 8,
            referer: false,
            cookie_store: false,
            user_agent: None,
            pool_max_idle_per_host: DEFAULT_POOL_MAX_IDLE_PER_HOST,
            pool_idle_timeout: DEFAULT_POOL_IDLE_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PoolKey {
    proxy: String,
    options: HttpClientOptions,
}

fn shared_pool() -> &'static Mutex<HashMap<PoolKey, Client>> {
    static POOL: OnceLock<Mutex<HashMap<PoolKey, Client>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Build a blocking HTTP client with HTTP/2 adaptive flow-control window,
/// TCP_NODELAY, and tuned per-host idle connection pooling.
pub fn build_client(config: &Config, options: &HttpClientOptions) -> Result<Client, String> {
    let mut builder = Client::builder()
        .connect_timeout(options.connect_timeout)
        .timeout(options.timeout)
        .tcp_nodelay(true)
        .http2_adaptive_window(true)
        .pool_max_idle_per_host(options.pool_max_idle_per_host)
        .pool_idle_timeout(options.pool_idle_timeout)
        .referer(options.referer)
        .redirect(if options.max_redirects == 0 {
            reqwest::redirect::Policy::none()
        } else {
            reqwest::redirect::Policy::limited(options.max_redirects)
        });

    if options.cookie_store {
        builder = builder.cookie_store(true);
    }
    if let Some(ua) = options.user_agent {
        builder = builder.user_agent(ua);
    }

    let proxy = config.proxy.trim();
    builder = if proxy.is_empty() {
        builder.no_proxy()
    } else {
        builder.proxy(reqwest::Proxy::all(proxy).map_err(|error| error.to_string())?)
    };

    builder.build().map_err(|error| error.to_string())
}

/// Return a cached, cheaply-cloned `Client` sharing the underlying HTTP/2
/// connection pool for stateless requests (i.e. `cookie_store == false`).
/// When `cookie_store` is enabled, builds a fresh client so session cookies
/// do not leak across unrelated tasks.
pub fn shared_client(config: &Config, options: HttpClientOptions) -> Result<Client, String> {
    if options.cookie_store {
        return build_client(config, &options);
    }

    let key = PoolKey {
        proxy: config.proxy.trim().to_owned(),
        options,
    };

    if let Ok(guard) = shared_pool().lock()
        && let Some(existing) = guard.get(&key)
    {
        return Ok(existing.clone());
    }

    let created = build_client(config, &key.options)?;
    if let Ok(mut guard) = shared_pool().lock() {
        if guard.len() >= 16 {
            guard.clear();
        }
        guard.insert(key, created.clone());
    }
    Ok(created)
}

/// Returns true if the HTTP status indicates rate-limiting or transient server overload.
pub fn is_throttle_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::TOO_MANY_REQUESTS
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::REQUEST_TIMEOUT
    )
}

/// Returns true if the reqwest error indicates a timeout or throttle status (429/503/408).
pub fn is_throttle_error(error: &reqwest::Error) -> bool {
    if error.is_timeout() {
        return true;
    }
    error.status().is_some_and(is_throttle_status)
}

#[derive(Debug, Clone, Copy)]
pub struct AimdConfig {
    pub min_concurrency: usize,
    pub max_concurrency: usize,
    pub initial_concurrency: usize,
    pub increase_after_successes: usize,
    pub base_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for AimdConfig {
    fn default() -> Self {
        Self {
            min_concurrency: 1,
            max_concurrency: 8,
            initial_concurrency: 4,
            increase_after_successes: 4,
            base_backoff: Duration::from_millis(250),
            max_backoff: Duration::from_secs(8),
        }
    }
}

#[derive(Debug)]
struct AimdState {
    limit: usize,
    in_flight: usize,
    consecutive_successes: usize,
    throttle_streak: u32,
    backoff_until: Option<Instant>,
}

/// Additive-Increase / Multiplicative-Decrease (AIMD) adaptive concurrency controller
/// for batch HTTP downloads.
///
/// - Gradually increases concurrency by +1 after `increase_after_successes` consecutive successes.
/// - Halves concurrency (down to `min_concurrency`) on 429/503/timeout and applies exponential backoff.
pub struct AimdController {
    config: AimdConfig,
    state: Mutex<AimdState>,
    available: Condvar,
}

pub struct AimdPermit<'a> {
    controller: &'a AimdController,
}

impl Drop for AimdPermit<'_> {
    fn drop(&mut self) {
        let mut state = self
            .controller
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.in_flight = state.in_flight.saturating_sub(1);
        self.controller.available.notify_one();
    }
}

impl AimdController {
    pub fn new(mut config: AimdConfig) -> Self {
        config.min_concurrency = config.min_concurrency.max(1);
        config.max_concurrency = config.max_concurrency.max(config.min_concurrency);
        config.initial_concurrency = config
            .initial_concurrency
            .clamp(config.min_concurrency, config.max_concurrency);
        config.increase_after_successes = config.increase_after_successes.max(1);

        Self {
            config,
            state: Mutex::new(AimdState {
                limit: config.initial_concurrency,
                in_flight: 0,
                consecutive_successes: 0,
                throttle_streak: 0,
                backoff_until: None,
            }),
            available: Condvar::new(),
        }
    }

    pub fn current_limit(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .limit
    }

    pub fn in_flight(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .in_flight
    }

    /// Acquire a concurrency permit, waiting while `in_flight >= current_limit`
    /// or while an active throttle backoff window is in effect.
    pub fn acquire(&self) -> AimdPermit<'_> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(until) = state.backoff_until {
                let now = Instant::now();
                if until > now {
                    let wait = until - now;
                    let (next_state, _) = self
                        .available
                        .wait_timeout(state, wait)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state = next_state;
                    continue;
                }
                state.backoff_until = None;
            }

            if state.in_flight < state.limit {
                state.in_flight += 1;
                return AimdPermit { controller: self };
            }

            state = self
                .available
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Record a successful request. After `increase_after_successes` consecutive
    /// successes, increases the concurrency limit by 1 up to `max_concurrency`.
    pub fn on_success(&self) -> usize {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.throttle_streak = 0;
        state.consecutive_successes += 1;
        if state.consecutive_successes >= self.config.increase_after_successes {
            state.consecutive_successes = 0;
            if state.limit < self.config.max_concurrency {
                state.limit += 1;
                self.available.notify_one();
            }
        }
        state.limit
    }

    /// Record a throttle event (HTTP 429/503 or timeout).
    /// Halves the concurrency limit (floored at `min_concurrency`) and computes
    /// exponential backoff capped at `max_backoff`.
    pub fn on_throttle(&self) -> Duration {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.consecutive_successes = 0;
        state.limit = (state.limit / 2).max(self.config.min_concurrency);
        state.throttle_streak = state.throttle_streak.saturating_add(1);

        let shift = state.throttle_streak.saturating_sub(1).min(10);
        let multiplier = 1u32 << shift;
        let backoff = self
            .config
            .base_backoff
            .saturating_mul(multiplier)
            .min(self.config.max_backoff);

        if !backoff.is_zero() {
            let until = Instant::now() + backoff;
            state.backoff_until = Some(match state.backoff_until {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
        backoff
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::thread;

    #[test]
    fn aimd_increases_gradually_on_consecutive_successes() {
        let ctrl = AimdController::new(AimdConfig {
            min_concurrency: 1,
            max_concurrency: 6,
            initial_concurrency: 2,
            increase_after_successes: 3,
            base_backoff: Duration::ZERO,
            max_backoff: Duration::ZERO,
        });

        assert_eq!(ctrl.current_limit(), 2);
        assert_eq!(ctrl.on_success(), 2);
        assert_eq!(ctrl.on_success(), 2);
        // 3rd consecutive success bumps limit to 3
        assert_eq!(ctrl.on_success(), 3);

        // Next 3 successes bump to 4
        for _ in 0..2 {
            assert_eq!(ctrl.on_success(), 3);
        }
        assert_eq!(ctrl.on_success(), 4);

        // Clamps at max_concurrency
        for _ in 0..20 {
            ctrl.on_success();
        }
        assert_eq!(ctrl.current_limit(), 6);
    }

    #[test]
    fn aimd_halves_on_throttle_and_grows_backoff_exponentially() {
        let ctrl = AimdController::new(AimdConfig {
            min_concurrency: 1,
            max_concurrency: 16,
            initial_concurrency: 8,
            increase_after_successes: 2,
            base_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_millis(500),
        });

        let b1 = ctrl.on_throttle();
        assert_eq!(ctrl.current_limit(), 4);
        assert_eq!(b1, Duration::from_millis(100));

        let b2 = ctrl.on_throttle();
        assert_eq!(ctrl.current_limit(), 2);
        assert_eq!(b2, Duration::from_millis(200));

        let b3 = ctrl.on_throttle();
        assert_eq!(ctrl.current_limit(), 1);
        assert_eq!(b3, Duration::from_millis(400));

        // Floor at min_concurrency and cap at max_backoff
        let b4 = ctrl.on_throttle();
        assert_eq!(ctrl.current_limit(), 1);
        assert_eq!(b4, Duration::from_millis(500));

        // Success resets throttle streak so next throttle starts at base_backoff again
        ctrl.on_success();
        let b5 = ctrl.on_throttle();
        assert_eq!(b5, Duration::from_millis(100));
    }

    #[test]
    fn aimd_enforces_in_flight_limit_across_threads() {
        let ctrl = Arc::new(AimdController::new(AimdConfig {
            min_concurrency: 1,
            max_concurrency: 4,
            initial_concurrency: 2,
            increase_after_successes: 10,
            base_backoff: Duration::ZERO,
            max_backoff: Duration::ZERO,
        }));

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        thread::scope(|scope| {
            for _ in 0..8 {
                let ctrl = Arc::clone(&ctrl);
                let active = Arc::clone(&active);
                let peak = Arc::clone(&peak);
                scope.spawn(move || {
                    let _permit = ctrl.acquire();
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(10));
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });

        assert_eq!(ctrl.in_flight(), 0);
        assert!(peak.load(Ordering::SeqCst) <= 2);
    }

    #[test]
    fn throttle_status_detection() {
        assert!(is_throttle_status(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_throttle_status(StatusCode::SERVICE_UNAVAILABLE));
        assert!(is_throttle_status(StatusCode::REQUEST_TIMEOUT));
        assert!(!is_throttle_status(StatusCode::OK));
        assert!(!is_throttle_status(StatusCode::NOT_FOUND));
        assert!(!is_throttle_status(StatusCode::FORBIDDEN));
    }

    #[test]
    fn shared_client_builds_and_reuses_stateless_pool() {
        let config = Config::default();
        let opts = HttpClientOptions::default();
        let c1 = shared_client(&config, opts.clone()).expect("client 1");
        let c2 = shared_client(&config, opts).expect("client 2");
        // Both clients build cleanly with HTTP/2 adaptive window & pooling enabled
        drop((c1, c2));
    }
}
