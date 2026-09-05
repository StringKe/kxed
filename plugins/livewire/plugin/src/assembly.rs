//! Livewire plugin 的装配辅助：mesh 取用、端点与跨限额校验、身份换算与
//! attachment 回收器。

use super::config::LivewireSection;
use super::forward::LivewireAttachments;
use super::mesh::{InstalledLivewireMesh, LivewireMesh};
use kxed_core::plugin::{AppState, PluginResult, PluginStart};
use kxed_core::{Identity, ProcessTopology};
use kxed_livewire::Viewer;
use std::sync::Arc;

/// host 没有注入 mesh 就是单进程部署：直接取本地实现，plugin 因此不需要为
/// N=1 与 N>1 分出两条代码路径。
pub(crate) fn installed_mesh(state: &AppState) -> Arc<dyn LivewireMesh> {
    state
        .get::<InstalledLivewireMesh>()
        .unwrap_or_else(|| Arc::new(InstalledLivewireMesh::local()))
        .inner()
}

/// N>1 却拿到本地 mesh，说明 host 漏了注入。此时 page 只在本进程可见，归属其他
/// 进程的请求一律 NoRoute，是一次没有任何信号的静默分区，必须在 build 期拒停。
pub(crate) fn guard_mesh_topology(state: &AppState, mesh: &dyn LivewireMesh) -> PluginResult {
    let clustered = state
        .get::<ProcessTopology>()
        .is_some_and(|topology| topology.clustered);
    if clustered && !mesh.cluster_configured() {
        return Err(
            "Livewire runs in a clustered process without an installed mesh: the host must provide InstalledLivewireMesh before registering LivewirePlugin"
                .into(),
        );
    }
    Ok(())
}

/// attachment 回收器：peer 离开 live 集合与 keepalive 停止（ttl 过期）
/// 的清理都由这个周期任务执行，间隔取 connection_ttl 的三分之一。
pub(super) fn spawn_attach_reaper(
    ctx: &PluginStart,
    attachments: Arc<LivewireAttachments>,
    connection_ttl: std::time::Duration,
) -> PluginResult {
    let interval = (connection_ttl / 3).max(std::time::Duration::from_secs(1));
    let stop = ctx.stop_token();
    ctx.spawn("livewire-attach-reaper", async move {
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                _ = tokio::time::sleep(interval) => {}
            }
            attachments.reap();
        }
    })
}

pub(super) fn validate_cross_limits(
    section: &LivewireSection,
    limits: &kxed_livewire::LivewireLimits,
    clustered: bool,
) -> PluginResult {
    let forward = section.forward();
    let recovery = section.recovery();
    if forward.enabled.resolve(clustered) {
        if forward.stream_budget_bytes < limits.max_response_bytes {
            return Err(
                "livewire.forward.stream_budget_bytes must be >= the engine max_response_bytes"
                    .into(),
            );
        }
        if forward.max_channels > limits.max_pages {
            return Err("livewire.forward.max_channels must be <= the engine max_pages".into());
        }
        if forward.max_attachments > limits.max_pages {
            return Err("livewire.forward.max_attachments must be <= the engine max_pages".into());
        }
    }
    if recovery.mode.resolve(clustered) && recovery.max_store_bytes > limits.max_html_bytes {
        return Err(
            "livewire.recovery.max_store_bytes must be <= the engine max_html_bytes".into(),
        );
    }
    Ok(())
}

pub(super) fn validate_endpoint(endpoint: &str) -> PluginResult {
    if endpoint.starts_with('/') && endpoint.len() > 1 && !endpoint.contains('?') {
        Ok(())
    } else {
        Err("Livewire endpoint must be an absolute path without a query".into())
    }
}

pub(crate) fn viewer(identity: Option<&Identity>) -> Viewer {
    match identity {
        Some(identity) => {
            let viewer = Viewer::authenticated(identity.subject());
            match identity.tenant() {
                Some(tenant) => viewer.with_tenant(tenant),
                None => viewer,
            }
        }
        None => Viewer::anonymous(),
    }
}
