use super::TransportState;
use crate::plugin::PluginId;
use crate::server::Runtime;
use kxed_core::ConfigRepository;
use std::collections::BTreeMap;
use std::net::SocketAddr;

/// 就绪时写一条带版本与全部监听地址的 info，跨副本排障时据此确认每个进程跑的是哪个版本、开了哪些端口。
pub(super) fn log_ready(runtime: &Runtime, addresses: &TransportState, http_tls: bool) {
    let bound =
        |addr: Option<SocketAddr>| addr.map_or_else(|| "off".to_owned(), |addr| addr.to_string());
    let named = |listeners: &BTreeMap<String, SocketAddr>| {
        if listeners.is_empty() {
            return "off".to_owned();
        }
        let entries: Vec<String> = listeners
            .iter()
            .map(|(name, addr)| format!("{name}={addr}"))
            .collect();
        entries.join(",")
    };
    let scheme = if http_tls { "https" } else { "http" };
    let http_url = format!("{scheme}://{}", addresses.http);
    let management_url = addresses
        .management
        .map_or_else(|| "off".to_owned(), |addr| format!("http://{addr}"));
    tracing::info!(
        target: "kxed::runtime",
        kxed_version = crate::server::metrics::build_info::KXED_VERSION,
        kxed_revision = crate::server::metrics::build_info::kxed_revision(),
        app_version = &*runtime.app_version,
        revision = &*runtime.app_revision,
        panic_strategy = crate::server::metrics::build_info::PANIC_STRATEGY,
        node = %runtime.fabric.local_id().hex(),
        http = %addresses.http,
        http_url = %http_url,
        http_listeners = %named(&addresses.http_listeners),
        http_redirect = %bound(addresses.http_redirect),
        websocket = %bound(addresses.ws),
        tcp = %named(&addresses.tcp),
        udp = %named(&addresses.udp),
        management = %bound(addresses.management),
        management_url = %management_url,
        mesh = %bound(addresses.mesh),
        "kxed ready"
    );
}

/// 明文 HTTP（无 TLS、非 HTTPS 反向代理）下 `Secure` Cookie 会被浏览器静默丢弃；
/// 仅在提示与 debug 启动日志给出可操作说明，绝不自动放宽生产默认安全基线。
pub(crate) fn plaintext_secure_cookie_hint(
    repository: &ConfigRepository,
    registered: &[PluginId],
    http_tls: bool,
) -> Option<String> {
    if http_tls || behind_forwarded_proxy(repository, registered) {
        return None;
    }
    #[cfg_attr(not(any(feature = "session", feature = "livecell")), allow(unused_mut))]
    let mut keys: Vec<&'static str> = Vec::new();
    #[cfg(feature = "session")]
    if registered.contains(&PluginId::of::<crate::plugins::session::SessionPlugin>())
        && repository
            .config::<crate::plugins::session::SessionConfig>()
            .ok()
            .is_some_and(|config| config.cookie.secure)
    {
        keys.push("session.cookie.secure");
    }
    #[cfg(feature = "livecell")]
    if registered.contains(&PluginId::of::<kxed_plugins::livecell::LivecellPlugin>())
        && repository
            .config::<kxed_plugins::livecell::LivecellConfig>()
            .ok()
            .is_some_and(|config| config.session_cookie().secure)
    {
        keys.push("livecell.session_cookie.secure");
    }
    if keys.is_empty() {
        return None;
    }
    Some(format!(
        "{} is true while HTTP is served over plaintext http:// (no TLS or forwarded HTTPS proxy): browsers silently drop Secure cookies on http://; for local HTTP development set {} to false in config/environments/local/, or serve behind HTTPS (keep true in production)",
        keys.join(" and "),
        keys.join(" and "),
    ))
}

#[cfg(feature = "security")]
fn behind_forwarded_proxy(repository: &ConfigRepository, registered: &[PluginId]) -> bool {
    use crate::plugins::security::{SecurityConfig, TrustedProxyPolicy};
    super::security_registered(registered)
        && repository
            .config::<SecurityConfig>()
            .ok()
            .is_some_and(|config| {
                config.trusted_proxy.policy == TrustedProxyPolicy::ForwardedHeaders
            })
}

#[cfg(not(feature = "security"))]
fn behind_forwarded_proxy(_repository: &ConfigRepository, _registered: &[PluginId]) -> bool {
    false
}

/// debug 构建启动时对明文 HTTP + Secure Cookie 打出告警提示，release 保持静默。
pub(super) fn warn_plaintext_secure_cookies(
    repository: &ConfigRepository,
    registered: &[PluginId],
    http_tls: bool,
) {
    if !cfg!(debug_assertions) {
        return;
    }
    if let Some(hint) = plaintext_secure_cookie_hint(repository, registered, http_tls) {
        tracing::warn!(target: "kxed::runtime", category = "cookie", "{hint}");
    }
}

/// glibc 默认按核数创建 malloc arena，多线程长时间运行的进程 RSS 会远高于实际占用；
/// 只提示不改写，取舍留给部署（容器镜像通常设 `MALLOC_ARENA_MAX=2`）。
pub(super) fn hint_malloc_arenas() {
    if cfg!(all(target_os = "linux", target_env = "gnu"))
        && std::env::var_os("MALLOC_ARENA_MAX").is_none()
    {
        tracing::info!(
            target: "kxed::runtime",
            category = "memory",
            "MALLOC_ARENA_MAX is not set; glibc creates up to 8 malloc arenas per core, set it (for example to 2) to bound resident memory"
        );
    }
}

/// handler panic 的收口依赖 unwind：`panic = "abort"` 下任何一个 handler panic 都会直接结束整个进程。
pub(super) fn warn_panic_abort() {
    if cfg!(panic = "abort") {
        tracing::warn!(
            target: "kxed::runtime",
            category = "panic",
            "the binary is built with panic = \"abort\": a panic in any handler terminates the whole process instead of failing one request"
        );
    }
}
