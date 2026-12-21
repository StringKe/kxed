//! `NshPlugin` 路由声明、配置校验与进程内拓扑诊断辅助。

use crate::delivery::DeliverySigningKey;
use crate::nsh::{NshConfig, NshWebConfig};
use axum::http::Method;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{ExposeSecret, ProcessLocalSurface, ProcessTopology};

pub(super) const PROCESS_LOCAL_MEMORY: &str = "NshPlugin uses MemoryDeliveryStore, so published .nshpkg packages and asset blobs only exist in this process; enable NshPlugin::with_sql_store() / NshPlugin::with_shared_delivery() with a shared store, or set fabric.allow_process_local = [\"object_store\"]";
#[cfg(feature = "nsh-sql")]
pub(super) const PROCESS_LOCAL_DATABASE: &str = "NshPlugin SQL store points at an in-memory SQLite database, so published packages are process-local; use PostgreSQL/MySQL/TiDB or set fabric.allow_process_local = [\"object_store\"]";

pub(super) fn parse_config_signing_key(
    config: &NshConfig,
) -> PluginResult<Option<DeliverySigningKey>> {
    if let Some(secret) = &config.signing_key_base64 {
        let key = DeliverySigningKey::from_base64(secret.expose_secret())
            .map_err(|err| PluginError::config(format!("nsh.signing_key_base64: {err}")))?;
        return Ok(Some(key));
    }
    Ok(None)
}

pub(super) fn collect_routes(prefix: &str, web: Option<NshWebConfig>) -> Vec<RouteInfo> {
    let base = prefix.trim_end_matches('/');
    let mut routes = vec![
        RouteInfo::http(
            [Method::GET],
            format!("{base}/updates/{{app_id}}/{{channel}}/{{file}}"),
        ),
        RouteInfo::http(
            [Method::GET],
            format!("{base}/updates/{{app_id}}/{{channel}}/assets/{{file_name}}"),
        ),
        RouteInfo::http(
            [Method::GET],
            format!("{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/{{file}}"),
        ),
        RouteInfo::http(
            [Method::GET],
            format!("{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/assets/{{file_name}}"),
        ),
        RouteInfo::http(
            [Method::GET],
            format!("{base}/revocations/{{app_id}}/{{file}}"),
        ),
    ];
    if let Some(web) = web {
        let mount = web.mount_path.trim_end_matches('/');
        let root = if mount.is_empty() {
            "/".to_owned()
        } else {
            mount.to_owned()
        };
        routes.push(RouteInfo::http([Method::GET], root));
        routes.push(RouteInfo::http([Method::GET], format!("{mount}/{{*path}}")));
    }
    routes
}

pub(super) fn warn_memory_if_clustered(ctx: &PluginRun) {
    if let Ok(topology) = ctx.require_state::<ProcessTopology>() {
        if !topology.acknowledges_process_local(ProcessLocalSurface::ObjectStore) {
            topology.when_clustered(|| {
                tracing::warn!(target: "kxed::nsh", "{PROCESS_LOCAL_MEMORY}");
            });
        }
    }
}
