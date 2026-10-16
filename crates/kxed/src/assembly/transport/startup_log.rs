use super::TransportState;
use crate::runtime::Runtime;
use std::collections::BTreeMap;
use std::net::SocketAddr;

/// 就绪时写一条带版本与全部监听地址的 info，跨副本排障时据此确认每个进程跑的是哪个版本、开了哪些端口。
pub(super) fn log_ready(runtime: &Runtime, addresses: &TransportState) {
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
    tracing::info!(
        target: "kxed::runtime",
        kxed_version = crate::runtime::metrics::build_info::KXED_VERSION,
        app_version = &*runtime.app_version,
        panic_strategy = crate::runtime::metrics::build_info::PANIC_STRATEGY,
        node = %runtime.fabric.local_id().hex(),
        http = %addresses.http,
        websocket = %bound(addresses.ws),
        tcp = %named(&addresses.tcp),
        udp = %named(&addresses.udp),
        management = %bound(addresses.management),
        "kxed ready"
    );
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
