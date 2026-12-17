//! 独立 HTTP 监听的合并、地址解析、回环校验、端口绑定与 accept 任务启动。

use super::bind::bind_failed;
use super::sockets::BoundHttpListener;
use super::spawn::spawn_http;
use crate::app::Listeners;
use crate::plugin::{PluginError, PluginResult};
use crate::protocol::http::{bind as http_bind, ServeOptions};
use crate::protocol::track_http_requests;
use crate::server::{HttpListener, Runtime};
use axum::Router as AxumRouter;
use kxed_core::{claims_reserved_http_path, ExtraHttpListeners, HttpListenerService};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

/// 已解析出最终地址的独立 HTTP 监听计划条目（尚未绑定端口）。
pub(super) struct PlannedHttpListener {
    pub(super) name: String,
    pub(super) setting: String,
    pub(super) addr: SocketAddr,
    pub(super) router: AxumRouter,
}

/// 合并 `App::http_listener` 与插件经 `ExtraHttpListeners` 登记的条目，校验重名、保留路径、地址与回环约束。
pub(super) fn plan_http_listeners(
    app_listeners: &mut Listeners<HttpListenerService>,
    plugin_listeners: Option<&ExtraHttpListeners>,
    binds: &BTreeMap<String, SocketAddr>,
    public_enabled: bool,
) -> PluginResult<Vec<PlannedHttpListener>> {
    let app_entries = std::mem::take(&mut app_listeners.entries);
    let plugin_entries = match plugin_listeners {
        Some(extra) => extra.seal()?,
        None => Vec::new(),
    };
    if !public_enabled {
        return Ok(Vec::new());
    }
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
    for configured in binds.keys() {
        if !merged.iter().any(|(name, _, _)| name == configured) {
            return Err(PluginError::config(format!(
                "server.http.listeners.{configured} is configured but no HTTP listener `{configured}` is registered"
            )));
        }
    }
    let mut planned = Vec::with_capacity(merged.len());
    for (name, service, from_app) in merged {
        let (router, explicit_bind, loopback_only) = service.into_parts();
        if claims_reserved_http_path(&router) {
            return Err(PluginError::config(format!(
                "http listener `{name}` claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed"
            )));
        }
        let (addr, setting) = resolve_bind(&name, explicit_bind, binds, from_app)?;
        if loopback_only && !addr.ip().to_canonical().is_loopback() {
            return Err(PluginError::config(format!(
                "{setting} {addr} must be a loopback address because HTTP listener `{name}` requires loopback_only"
            )));
        }
        planned.push(PlannedHttpListener {
            name,
            setting,
            addr,
            router,
        });
    }
    Ok(planned)
}

/// 预检阶段针对 `App::http_listener` 登记的条目解析地址（插件登记的监听在 `start` 阶段才产生）。
pub(super) fn planned_app_http_listeners(
    app_listeners: &Listeners<HttpListenerService>,
    binds: &BTreeMap<String, SocketAddr>,
) -> PluginResult<Vec<(String, SocketAddr)>> {
    let mut planned = Vec::with_capacity(app_listeners.entries.len());
    for entry in &app_listeners.entries {
        if claims_reserved_http_path(entry.service.router()) {
            return Err(PluginError::config(format!(
                "http listener `{}` claimed a reserved path: /healthz, /readyz, and /metrics are reserved by kxed",
                entry.name
            )));
        }
        let (addr, setting) = resolve_bind(&entry.name, entry.service.bind_addr(), binds, true)?;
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

fn resolve_bind(
    name: &str,
    explicit: Option<SocketAddr>,
    binds: &BTreeMap<String, SocketAddr>,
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
    if let Some(&addr) = binds.get(name) {
        return Ok((addr, format!("server.http.listeners.{name}.bind")));
    }
    Err(PluginError::config(format!(
        "HTTP listener `{name}` has no bind address; set HttpListenerService::with_bind_addr or server.http.listeners.{name}.bind"
    )))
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
        // 独立 HTTP 监听走 Business 准入（自动注入 AppCtx、追踪在途请求并隔离 /healthz /readyz /metrics）。
        let router = track_http_requests(
            bound.router,
            runtime.clone(),
            grpc.clone(),
            HttpListener::Business,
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
