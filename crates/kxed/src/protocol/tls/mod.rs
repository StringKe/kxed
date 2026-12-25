//! 进程内 TLS 终止：HTTP、独立 WebSocket 与业务 TCP 共用一份可热加载的多域名 SNI 证书解析器；management 始终明文。

#[cfg(feature = "tls-acme")]
mod acme;
#[cfg(feature = "tls-acme")]
mod acme_cache;
#[cfg(feature = "tls-acme")]
mod acme_challenge;
#[cfg(feature = "tls-acme")]
mod acme_dns;
#[cfg(all(test, feature = "tls-acme"))]
mod acme_dns_tests;
#[cfg(all(test, feature = "tls-acme"))]
mod acme_tests;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod handshake;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod redirect;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod reload;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod reloader;
#[cfg(any(feature = "tls", feature = "tls-ring"))]
mod sni;
pub(crate) mod tcp_io;
#[cfg(all(test, any(feature = "tls", feature = "tls-ring")))]
mod tests;
#[cfg(all(test, any(feature = "tls", feature = "tls-ring")))]
mod tests_mtls;

use crate::plugin::{PluginResult, PluginStopToken};
use crate::server::TlsSettings;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

#[cfg(any(feature = "tls", feature = "tls-ring"))]
pub(crate) use handshake::{TlsHandshake, negotiated_h2};
#[cfg(any(feature = "tls", feature = "tls-ring"))]
pub(crate) use redirect::{AcmeChallengeStore, RedirectHostAllowlist, router as redirect_router};

/// feature 关闭时配置层已拒绝 `server.tls.enabled = true`，这里不可能有值。
#[cfg(not(any(feature = "tls", feature = "tls-ring")))]
#[derive(Clone)]
pub(crate) enum TlsHandshake {}

/// 每个 listener 一个握手入口：ALPN 按 listener 不同，证书由同一个热加载 SNI resolver 提供。
#[derive(Default)]
pub(crate) struct TlsAcceptors {
    pub(crate) http: Option<TlsHandshake>,
    pub(crate) websocket: Option<TlsHandshake>,
    pub(crate) tcp: Option<TlsHandshake>,
    #[cfg(any(feature = "tls", feature = "tls-ring"))]
    reloader: Option<reloader::Reloader>,
    #[cfg(any(feature = "tls", feature = "tls-ring"))]
    challenges: AcmeChallengeStore,
    #[cfg(feature = "tls-acme")]
    acme: Option<acme::AcmeRunner>,
}

impl TlsAcceptors {
    /// 证书与私钥在绑定监听的同一阶段加载，读不到、解析失败或不匹配时启动失败。
    #[cfg(any(feature = "tls", feature = "tls-ring"))]
    pub(crate) fn load(settings: Option<&TlsSettings>, http2: bool) -> Result<Self, String> {
        let Some(settings) = settings else {
            return Ok(Self::default());
        };
        reload::acceptors(settings, http2)
    }

    #[cfg(not(any(feature = "tls", feature = "tls-ring")))]
    pub(crate) fn load(settings: Option<&TlsSettings>, _http2: bool) -> Result<Self, String> {
        match settings {
            None => Ok(Self::default()),
            Some(_) => {
                Err("server.tls.enabled requires kxed built with feature tls or tls-ring".into())
            }
        }
    }

    /// 返回轮询证书文件的任务；未启用 TLS 或无磁盘证书时为 None。
    pub(crate) fn take_reload_task(
        &mut self,
        stop: PluginStopToken,
    ) -> Option<impl std::future::Future<Output = PluginResult> + Send + 'static> {
        #[cfg(any(feature = "tls", feature = "tls-ring"))]
        {
            self.reloader.take().map(|reloader| reloader.run(stop))
        }
        #[cfg(not(any(feature = "tls", feature = "tls-ring")))]
        {
            drop(stop);
            None::<std::future::Ready<PluginResult>>
        }
    }

    /// 返回后台 ACME 签发与自动续期任务；未启用 ACME 时为 None。
    pub(crate) fn take_acme_task(
        &mut self,
        stop: PluginStopToken,
    ) -> Option<impl std::future::Future<Output = PluginResult> + Send + 'static> {
        #[cfg(feature = "tls-acme")]
        {
            self.acme.take().map(|runner| runner.run(stop))
        }
        #[cfg(not(feature = "tls-acme"))]
        {
            drop(stop);
            None::<std::future::Ready<PluginResult>>
        }
    }

    #[cfg(any(feature = "tls", feature = "tls-ring"))]
    pub(crate) fn challenge_store(&self) -> AcmeChallengeStore {
        self.challenges.clone()
    }
}

const LISTENERS: [&str; 3] = ["http", "websocket", "tcp"];
const RELOAD_RESULTS: [&str; 3] = ["ok", "error", "unchanged"];
const HANDSHAKE_PROFILES: [(&str, &str); 3] =
    [("1.3", "hybrid_pq"), ("1.3", "classic"), ("1.2", "classic")];

static HANDSHAKES: [[AtomicU64; 3]; 3] = [
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
];
static HANDSHAKE_FAILURES: [AtomicU64; 3] =
    [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static RELOADS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static NOT_AFTER_SECONDS: AtomicI64 = AtomicI64::new(0);

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
fn record_handshake(listener: &'static str, version: &'static str, key_exchange: &'static str) {
    let Some(listener_index) = LISTENERS.iter().position(|label| *label == listener) else {
        return;
    };
    if let Some(profile_index) = HANDSHAKE_PROFILES
        .iter()
        .position(|&(ver, kx)| ver == version && kx == key_exchange)
    {
        HANDSHAKES[listener_index][profile_index].fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
fn record_handshake_failure(listener: &'static str) {
    if let Some(index) = LISTENERS.iter().position(|label| *label == listener) {
        HANDSHAKE_FAILURES[index].fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
fn record_reload(result: &'static str) {
    if let Some(index) = RELOAD_RESULTS.iter().position(|label| *label == result) {
        RELOADS[index].fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg_attr(not(any(feature = "tls", feature = "tls-ring")), allow(dead_code))]
fn record_not_after(seconds: i64) {
    NOT_AFTER_SECONDS.store(seconds, Ordering::Relaxed);
}

/// 只在启用 TLS 的 feature 下输出：没有编进 TLS 的二进制不声明这组 family。
pub(crate) fn render_tls_metrics(output: &mut String) {
    if !cfg!(any(feature = "tls", feature = "tls-ring")) {
        return;
    }
    let _ = writeln!(
        output,
        "# HELP kxed_tls_certificate_expiry_timestamp_seconds Unix time when the served certificate expires; 0 before one is loaded."
    );
    let _ = writeln!(
        output,
        "# TYPE kxed_tls_certificate_expiry_timestamp_seconds gauge"
    );
    let _ = writeln!(
        output,
        "kxed_tls_certificate_expiry_timestamp_seconds {}",
        NOT_AFTER_SECONDS.load(Ordering::Relaxed)
    );
    let _ = writeln!(
        output,
        "# HELP kxed_tls_reload_total Certificate file polls, by outcome."
    );
    let _ = writeln!(output, "# TYPE kxed_tls_reload_total counter");
    for (outcome, value) in RELOAD_RESULTS.iter().zip(&RELOADS) {
        let _ = writeln!(
            output,
            "kxed_tls_reload_total{{outcome=\"{outcome}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
    let _ = writeln!(
        output,
        "# HELP kxed_tls_handshakes_total Completed TLS handshakes, by listener protocol, TLS version, and key exchange class."
    );
    let _ = writeln!(output, "# TYPE kxed_tls_handshakes_total counter");
    for (protocol, counts) in LISTENERS.iter().zip(&HANDSHAKES) {
        for ((version, key_exchange), value) in HANDSHAKE_PROFILES.iter().zip(counts) {
            let _ = writeln!(
                output,
                "kxed_tls_handshakes_total{{protocol=\"{protocol}\",version=\"{version}\",key_exchange=\"{key_exchange}\"}} {}",
                value.load(Ordering::Relaxed)
            );
        }
    }
    let _ = writeln!(
        output,
        "# HELP kxed_tls_handshake_failure_total TLS handshakes that failed or timed out, by listener protocol."
    );
    let _ = writeln!(output, "# TYPE kxed_tls_handshake_failure_total counter");
    for (protocol, value) in LISTENERS.iter().zip(&HANDSHAKE_FAILURES) {
        let _ = writeln!(
            output,
            "kxed_tls_handshake_failure_total{{protocol=\"{protocol}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}
