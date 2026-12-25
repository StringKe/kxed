//! 独立 HTTP 监听的合并、地址解析、回环校验、请求体上限解析、端口绑定与 accept 任务启动。

use super::sockets::{BoundHttpListener, bind_failed};
use super::spawn::spawn_http;
use crate::app::Listeners;
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::http::{ServeOptions, bind as http_bind};
use crate::protocol::track_http_requests_with_body_limit;
use crate::server::{HttpListener, HttpListenerConfig, MAX_HTTP_BODY_LIMIT, Runtime};
use axum::Router as AxumRouter;
use kxed_core::{ExtraHttpListeners, HttpListenerService, ProcessRole, claims_reserved_http_path};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

/// 已解析出最终地址与可选请求体上限的独立 HTTP 监听计划条目（尚未绑定端口）。
pub(super) struct PlannedHttpListener {
    pub(super) name: String,
    pub(super) setting: String,
    pub(super) addr: SocketAddr,
    pub(super) router: AxumRouter,
    pub(super) max_body_bytes: Option<usize>,
}

/// 合并 `App::http_listener` 与插件经 `ExtraHttpListeners` 登记的条目，按公网开关与角色筛选后校验重名、保留路径、地址、上限与回环约束。
pub(super) fn plan_http_listeners(
    app_listeners: &mut Listeners<HttpListenerService>,
    plugin_listeners: Option<&ExtraHttpListeners>,
    configs: &BTreeMap<String, HttpListenerConfig>,
    public_enabled: bool,
    role: ProcessRole,
    max_in_flight_body_bytes: usize,
) -> PluginResult<Vec<PlannedHttpListener>> {
    let app_entries = std::mem::take(&mut app_listeners.entries);
    let plugin_entries = match plugin_listeners {
        Some(extra) => extra.seal()?,
        None => Vec::new(),
    };
    let mut merged: Vec<(String, HttpListenerService, bool)> =
        Vec::with_capacity(app_entries.len() + plugin_entries.len());
    for entry in app_entries {
        merged.push((entry.name, entry.service, true));
    }
    for entry in plugin_entries {
        if merged.iter().any(|(name, _, _)| *name == entry.name) {
            return Err(PluginError::config(format!(
                "http listener `{}` is registered both on App::http_listener and by a plugin",
                entry.name
            )));
        }
        merged.push((entry.name, entry.service, false));
    }
    if public_enabled {
        for configured in configs.keys() {
            if !merged.iter().any(|(name, _, _)| name == configured) {
                return Err(PluginError::config(format!(
                    "server.http.listeners.{configured} is configured but no HTTP listener `{configured}` is registered"
                )));
            }
        }
    }
    let mut planned = Vec::with_capacity(merged.len());
    for (name, service, from_app) in merged {
        validate_service_constraints(&name, &service, Some(max_in_flight_body_bytes))?;
        if !service.bind_policy().is_active(public_enabled, role) {
            continue;
        }
        let explicit_bind = service.bind_addr();
        let loopback_only = service.is_loopback_only();
        let explicit_max_body = service.max_body_bytes();
        let router = service.into_router();
        let (addr, setting) = resolve_bind(&name, explicit_bind, configs, from_app)?;
        if loopback_only && !addr.ip().to_canonical().is_loopback() {
            return Err(PluginError::config(format!(
                "{setting} {addr} must be a loopback address because HTTP listener `{name}` requires loopback_only"
            )));
        }
        let max_body_bytes = resolve_max_body_bytes(&name, explicit_max_body, configs);
        planned.push(PlannedHttpListener {
            name,
            setting,
            addr,
            router,
            max_body_bytes,
        });
    }
    Ok(planned)
}

/// 预检阶段针对 `App::http_listener` 登记的条目解析地址并校验约束（插件登记的监听在 `start` 阶段才产生）。
pub(super) fn planned_app_http_listeners(
    app_listeners: &Listeners<HttpListenerService>,
    configs: &BTreeMap<String, HttpListenerConfig>,
    public_enabled: bool,
    role: ProcessRole,
    max_in_flight_body_bytes: usize,
) -> PluginResult<Vec<(String, SocketAddr)>> {
    let mut planned = Vec::with_capacity(app_listeners.entries.len());
    for entry in &app_listeners.entries {
        validate_service_constraints(&entry.name, &entry.service, Some(max_in_flight_body_bytes))?;
        if !entry.service.bind_policy().is_active(public_enabled, role) {
            continue;
        }
        let (addr, setting) = resolve_bind(&entry.name, entry.service.bind_addr(), configs, true)?;
        if entry.service.is_loopback_only() && !addr.ip().to_canonical().is_loopback() {
            return Err(PluginError::config(format!(
                "{setting} {addr} must be a loopback address because HTTP listener `{}` requires loopback_only",
                entry.name
            )));
        }
        planned.push((setting, addr));
    }
    Ok(planned)
}

/// 校验与进程角色无关的监听声明约束：保留路径、无公网模式回环强制与单请求体上限范围。
pub(super) fn validate_service_constraints(
    name: &str,
    service: &HttpListenerService,
    max_in_flight_body_bytes: Option<usize>,
) -> PluginResult {
    if claims_reserved_http_path(service.router()) {
        return Err(PluginError::config(format!(
            "http listener `{name}` claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed"
        )));
    }
    if service.bind_policy().requires_loopback() && !service.is_loopback_only() {
        return Err(PluginError::config(format!(
            "http listener `{name}` allows binding without public connections or as worker_only, so it must set with_loopback_only(true)"
        )));
    }
    if let Some(limit) = service.max_body_bytes() {
        if !(1..=MAX_HTTP_BODY_LIMIT).contains(&limit) {
            return Err(PluginError::config(format!(
                "http listener `{name}` max_body_bytes must be within 1..={MAX_HTTP_BODY_LIMIT}"
            )));
        }
        if let Some(budget) = max_in_flight_body_bytes {
            if limit > budget {
                return Err(PluginError::config(format!(
                    "http listener `{name}` max_body_bytes ({limit}) exceeds server.http.max_in_flight_body_bytes ({budget})"
                )));
            }
        }
    }
    Ok(())
}

fn resolve_bind(
    name: &str,
    explicit: Option<SocketAddr>,
    configs: &BTreeMap<String, HttpListenerConfig>,
    from_app: bool,
) -> PluginResult<(SocketAddr, String)> {
    if let Some(addr) = explicit {
        let setting = if from_app {
            format!("App::http_listener(\"{name}\") explicit bind")
        } else {
            format!("plugin HTTP listener `{name}` explicit bind")
        };
        return Ok((addr, setting));
    }
    if let Some(addr) = configs.get(name).and_then(|cfg| cfg.bind) {
        return Ok((addr, format!("server.http.listeners.{name}.bind")));
    }
    Err(PluginError::config(format!(
        "HTTP listener `{name}` has no bind address; set HttpListenerService::with_bind_addr or server.http.listeners.{name}.bind"
    )))
}

fn resolve_max_body_bytes(
    name: &str,
    explicit: Option<usize>,
    configs: &BTreeMap<String, HttpListenerConfig>,
) -> Option<usize> {
    explicit.or_else(|| configs.get(name).and_then(|cfg| cfg.max_body_bytes))
}

pub(super) async fn bind_http_listeners(
    planned: Vec<PlannedHttpListener>,
) -> PluginResult<Vec<BoundHttpListener>> {
    let mut bound = Vec::with_capacity(planned.len());
    for item in planned {
        let (listener, actual) = http_bind(item.addr)
            .await
            .map_err(bind_failed(item.setting, item.addr))?;
        bound.push(BoundHttpListener {
            name: item.name,
            addr: actual,
            listener,
            router: item.router,
            max_body_bytes: item.max_body_bytes,
        });
    }
    Ok(bound)
}

pub(super) fn spawn_extra_http_listeners(
    runtime: &Arc<Runtime>,
    grpc: &crate::protocol::http::grpc_stream::GrpcDrain,
    listeners: Vec<BoundHttpListener>,
) {
    let goaway = runtime
        .plugin_state
        .get::<kxed_core::HttpDrainSignal>()
        .map(|signal| signal.0.clone());
    for bound in listeners {
        // 独立 HTTP 监听走 Business 准入（自动注入 AppCtx、追踪在途请求并隔离 /healthz /readyz /metrics），
        // 可按监听覆写单请求体上限，未指定时沿用全局 server.http.max_body_bytes。
        let router = track_http_requests_with_body_limit(
            bound.router,
            runtime.clone(),
            grpc.clone(),
            HttpListener::Business,
            bound.max_body_bytes,
        );
        let options = ServeOptions {
            goaway: goaway.clone(),
            ..ServeOptions::default()
        };
        spawn_http(
            runtime,
            bound.listener,
            router,
            HttpListener::Business,
            options,
        );
    }
}
