mod peer;
#[cfg(test)]
mod tests;

pub use peer::{DEFAULT_BROADCAST_CONCURRENCY, MeshPeerClient};

use crate::mesh::registry::MeshRegistry;
use crate::mesh::types::{MeshInstanceInfo, MeshPeerInfo};
use kxed_core::{AppCtx, RequestContext};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub(crate) const META_TENANT_ID: &str = "x-tenant-id";

/// 注入到 `AppState` 的运行时共享状态。
#[derive(Clone)]
pub(crate) struct MeshRuntime {
    pub(crate) local_slug: String,
    pub(crate) local_instance_id: String,
    pub(crate) default_call_timeout: Duration,
    pub(crate) bound_addr: Arc<OnceLock<SocketAddr>>,
    pub(crate) registry: Arc<MeshRegistry>,
}

/// 面向业务代码的 Mesh 客户端句柄，通过 `ctx.mesh()` 获取。
#[derive(Clone)]
pub struct MeshClient {
    runtime: Option<Arc<MeshRuntime>>,
    request_id: Option<String>,
    tenant_id: Option<String>,
    deadline: Option<Instant>,
}

impl MeshClient {
    pub(crate) fn new(runtime: Option<Arc<MeshRuntime>>, ctx: &AppCtx) -> Self {
        let request_id = ctx.request_context().map(|req| req.request_id().to_owned());
        let tenant_id = ctx
            .explicit_tenant()
            .map(|tenant| tenant.as_str().to_owned())
            .or_else(|| {
                ctx.request_context()
                    .and_then(RequestContext::identity)
                    .and_then(|identity| identity.tenant().map(str::to_owned))
            });
        let deadline = ctx.deadline();
        Self {
            runtime,
            request_id,
            tenant_id,
            deadline,
        }
    }

    /// 返回绑定到目标服务 `slug` 的对端调用句柄（正反向连接透明复用）。
    pub fn peer(&self, slug: impl Into<String>) -> MeshPeerClient {
        MeshPeerClient {
            runtime: self.runtime.clone(),
            peer_slug: slug.into(),
            instance_id: None,
            timeout: None,
            concurrency: None,
            request_id: self.request_id.clone(),
            tenant_id: self.tenant_id.clone(),
            deadline: self.deadline,
            meta: BTreeMap::new(),
        }
    }

    /// 返回当前所有在线对端连接列表（含 `slug`、`instance_id`、`direction`、`draining`、`in_flight`）。
    pub fn peers(&self) -> Vec<MeshPeerInfo> {
        self.runtime
            .as_ref()
            .map_or_else(Vec::new, |rt| rt.registry.peers())
    }

    /// 返回按 `(slug, instance_id)` 聚合的在线对端实例视图列表。
    pub fn instances(&self) -> Vec<MeshInstanceInfo> {
        self.runtime
            .as_ref()
            .map_or_else(Vec::new, |rt| rt.registry.instances())
    }

    /// 返回本实例独立 Mesh 监听器实际绑定的地址；未开启入站监听或尚未启动时返回 `None`。
    pub fn bound_addr(&self) -> Option<SocketAddr> {
        self.runtime
            .as_ref()
            .and_then(|rt| rt.bound_addr.get().copied())
    }

    /// 主动触发本机排水通知，向全部已连接对端发送 `Drain` 帧以停止派发新请求。
    pub fn begin_drain(&self) {
        if let Some(rt) = &self.runtime {
            rt.registry.begin_drain();
        }
    }

    /// 返回本实例对外通告的本地服务 `slug`；未安装插件时返回 `None`。
    pub fn local_slug(&self) -> Option<&str> {
        self.runtime.as_ref().map(|rt| rt.local_slug.as_str())
    }

    /// 返回本实例对外通告的 `instance_id`；未安装插件时返回 `None`。
    pub fn local_instance_id(&self) -> Option<&str> {
        self.runtime
            .as_ref()
            .map(|rt| rt.local_instance_id.as_str())
    }

    /// `mesh.default_call_timeout`：流没有调用那样的内建期限，需要整体限时的流读取沿用它。
    #[cfg_attr(not(feature = "auth"), allow(dead_code))]
    pub(crate) fn default_call_timeout(&self) -> Option<Duration> {
        self.runtime.as_ref().map(|rt| rt.default_call_timeout)
    }
}
