use super::MAX_TCP_FRAME_LEN;
use super::http_listeners::validate_service_constraints;
use crate::app::Listeners;
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::{Router, TcpService, UdpService};
use kxed_core::ConfigRepository;

pub(super) fn check_registrations(
    router: Option<&Router>,
    repository: &ConfigRepository,
    http_listeners: &Listeners<kxed_core::HttpListenerService>,
    tcp: &Listeners<TcpService>,
    udp: &Listeners<UdpService>,
    public_enabled: bool,
) -> PluginResult {
    if let Some(error) = router.and_then(|router| router.startup_errors.first()) {
        return Err(error.clone().into());
    }
    check_routes_and_listeners(router, repository, http_listeners, tcp, udp, public_enabled)
}

/// 预检自己列出路由表的全部 `startup_errors`，只调这一半。
pub(super) fn check_routes_and_listeners(
    router: Option<&Router>,
    repository: &ConfigRepository,
    http_listeners: &Listeners<kxed_core::HttpListenerService>,
    tcp: &Listeners<TcpService>,
    udp: &Listeners<UdpService>,
    public_enabled: bool,
) -> PluginResult {
    // `http_router` 与 `map_http` 交来的 graph 不经路径登记，保留路径只能在整张 graph 上判定。
    if router.is_some_and(|router| kxed_core::claims_reserved_http_path(&router.inner)) {
        return Err("route conflict: /healthz, /readyz, and /metrics are reserved by kxed".into());
    }
    if let Some(error) = router.and_then(Router::top_level_layer_error) {
        return Err(error.into());
    }
    if let Some(error) = router.and_then(Router::auth_decl_error) {
        return Err(error.into());
    }
    if let Some(router) = router {
        router
            .check_host_routes(repository)
            .map_err(PluginError::config)?;
    }
    http_listeners.check("http_listener")?;
    for listener in &http_listeners.entries {
        validate_service_constraints(&listener.name, &listener.service, None)?;
    }
    tcp.check("tcp")?;
    udp.check("udp")?;
    // 每连接的读缓冲与 codec scratch 都按 max_frame_len 增长，且不占 outbound 字节预算；
    // 没有上界时每连接的未计量内存由应用自己声明的值决定。
    for listener in &tcp.entries {
        let max_frame_len = listener.service.max_frame_len;
        if public_enabled && !(1..=MAX_TCP_FRAME_LEN).contains(&max_frame_len) {
            return Err(format!(
                "TcpService::with_max_frame_len of App::tcp(\"{}\") must be within 1..={MAX_TCP_FRAME_LEN}",
                listener.name
            )
            .into());
        }
    }
    Ok(())
}
