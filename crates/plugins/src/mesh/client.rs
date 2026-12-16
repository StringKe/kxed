use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::stream::MeshStream;
use crate::mesh::types::{MeshBroadcastFailure, MeshBroadcastReport, MeshPeerInfo};
use kxed_core::{AppCtx, RequestContext};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const META_TENANT_ID: &str = "x-tenant-id";

/// 注入到 `AppState` 的运行时共享状态。
#[derive(Clone)]
pub(crate) struct MeshRuntime {
    pub(crate) local_slug: String,
    pub(crate) local_instance_id: String,
    pub(crate) default_call_timeout: Duration,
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
            request_id: self.request_id.clone(),
            tenant_id: self.tenant_id.clone(),
            deadline: self.deadline,
            meta: BTreeMap::new(),
        }
    }

    /// 返回当前所有在线对端实例列表（含 `slug`、`instance_id`、`direction`、`draining`、`in_flight`）。
    pub fn peers(&self) -> Vec<MeshPeerInfo> {
        self.runtime
            .as_ref()
            .map_or_else(Vec::new, |rt| rt.registry.peers())
    }

    /// 主动触发本机排水通知，向全部已连接对端发送 `Drain` 帧以停止派发新请求。
    pub fn begin_drain(&self) {
        if let Some(rt) = &self.runtime {
            rt.registry.begin_drain();
        }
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

/// 面向特定目标服务的调用构造器，支持定向实例、自定义超时与元数据透传。
#[derive(Clone)]
pub struct MeshPeerClient {
    runtime: Option<Arc<MeshRuntime>>,
    peer_slug: String,
    instance_id: Option<String>,
    timeout: Option<Duration>,
    request_id: Option<String>,
    tenant_id: Option<String>,
    deadline: Option<Instant>,
    meta: BTreeMap<String, String>,
}

impl MeshPeerClient {
    /// 定向路由到该服务的指定 `instance_id`。
    #[must_use]
    pub fn instance(mut self, instance_id: impl Into<String>) -> Self {
        self.instance_id = Some(instance_id.into());
        self
    }

    /// 覆盖本次请求的默认调用超时。
    #[must_use]
    pub fn timeout(mut self, duration: Duration) -> Self {
        self.timeout = Some(duration);
        self
    }

    /// 附加透传给对端 `MeshCaller::meta` 的自定义键值对。
    #[must_use]
    pub fn with_meta(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.meta.insert(key.into(), value.into());
        self
    }

    /// 发起同步 RPC 调用，超时或 drop 时自动向对端发送 `Cancel` 帧。
    pub async fn call<Req, Resp>(&self, method: &str, req: &Req) -> Result<Resp, MeshError>
    where
        Req: Serialize,
        Resp: DeserializeOwned,
    {
        let rt = self.require_runtime()?;
        let payload = encode_payload(req)?;
        let session = rt
            .registry
            .select(&self.peer_slug, self.instance_id.as_deref())?;
        let timeout = self.effective_timeout(method, rt.default_call_timeout)?;
        let meta = self.build_meta(&rt.local_slug);
        let started = Instant::now();
        let reply_bytes = session.call(method, payload, timeout, meta).await;
        crate::mesh::trace::record_mesh("mesh.call", &self.peer_slug, method, started, reply_bytes.is_err());
        decode_payload(&reply_bytes?)
    }

    /// 发起异步通知（发后即忘，不等待对端回执）。
    pub async fn notify<Evt>(&self, topic: &str, evt: &Evt) -> Result<(), MeshError>
    where
        Evt: Serialize,
    {
        let rt = self.require_runtime()?;
        let payload = encode_payload(evt)?;
        let session = rt
            .registry
            .select(&self.peer_slug, self.instance_id.as_deref())?;
        let timeout = self.effective_timeout(topic, rt.default_call_timeout)?;
        let meta = self.build_meta(&rt.local_slug);
        let started = Instant::now();
        let res = session.notify(topic, payload, false, timeout, meta).await;
        crate::mesh::trace::record_mesh("mesh.notify", &self.peer_slug, topic, started, res.is_err());
        res
    }

    /// 发起带送达确认的异步通知，等待对端处理管线回发 `Ack`。
    pub async fn notify_ack<Evt>(&self, topic: &str, evt: &Evt) -> Result<(), MeshError>
    where
        Evt: Serialize,
    {
        let rt = self.require_runtime()?;
        let payload = encode_payload(evt)?;
        let session = rt
            .registry
            .select(&self.peer_slug, self.instance_id.as_deref())?;
        let timeout = self.effective_timeout(topic, rt.default_call_timeout)?;
        let meta = self.build_meta(&rt.local_slug);
        session.notify(topic, payload, true, timeout, meta).await
    }

    /// 打开一条与对端双向收发的实时流（带信用背压与取消传播）。
    pub async fn open_stream<Req>(&self, method: &str, req: &Req) -> Result<MeshStream, MeshError>
    where
        Req: Serialize,
    {
        let rt = self.require_runtime()?;
        let payload = encode_payload(req)?;
        let session = rt
            .registry
            .select(&self.peer_slug, self.instance_id.as_deref())?;
        let meta = self.build_meta(&rt.local_slug);
        session.open_stream(method, payload, meta).await
    }

    /// 将异步通知扇出到目标服务的全部在线实例并等待各实例 `Ack` 汇总结果。
    pub async fn broadcast_all<Evt>(
        &self,
        topic: &str,
        evt: &Evt,
    ) -> Result<MeshBroadcastReport, MeshError>
    where
        Evt: Serialize,
    {
        let rt = self.require_runtime()?;
        let payload = encode_payload(evt)?;
        let sessions = rt.registry.instances_of(&self.peer_slug);
        if sessions.is_empty() {
            return Err(MeshError::PeerOffline {
                peer: self.peer_slug.clone(),
            });
        }
        let timeout = self.effective_timeout(topic, rt.default_call_timeout)?;
        let meta = self.build_meta(&rt.local_slug);
        let total = sessions.len();

        let futures = sessions.into_iter().map(|session| {
            let payload = payload.clone();
            let meta = meta.clone();
            let topic = topic.to_owned();
            async move {
                let instance_id = session.instance_id().to_owned();
                let res = session.notify(&topic, payload, true, timeout, meta).await;
                (instance_id, res)
            }
        });
        let outcomes = futures_util::future::join_all(futures).await;
        let mut delivered = 0;
        let mut failed = Vec::new();
        for (instance_id, res) in outcomes {
            match res {
                Ok(()) => delivered += 1,
                Err(error) => failed.push(MeshBroadcastFailure { instance_id, error }),
            }
        }
        Ok(MeshBroadcastReport {
            total,
            delivered,
            failed,
        })
    }

    fn require_runtime(&self) -> Result<&Arc<MeshRuntime>, MeshError> {
        self.runtime.as_ref().ok_or(MeshError::NotRegistered)
    }

    fn effective_timeout(&self, method: &str, default: Duration) -> Result<Duration, MeshError> {
        let requested = self.timeout.unwrap_or(default);
        match self.deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(MeshError::Timeout {
                        peer: self.peer_slug.clone(),
                        method: method.to_owned(),
                    });
                }
                Ok(requested.min(remaining))
            }
            None => Ok(requested),
        }
    }

    fn build_meta(&self, local_slug: &str) -> Vec<(String, String)> {
        let mut merged = self.meta.clone();
        merged
            .entry("x-caller-app".to_owned())
            .or_insert_with(|| local_slug.to_owned());
        if let Some(request_id) = self
            .request_id
            .clone()
            .or_else(kxed_core::audit::current_request_id)
        {
            merged
                .entry("x-request-id".to_owned())
                .or_insert(request_id);
        }
        if let Some(tenant_id) = &self.tenant_id {
            merged
                .entry(META_TENANT_ID.to_owned())
                .or_insert_with(|| tenant_id.clone());
        }
        if let Some(traceparent) =
            kxed_core::trace::current().map(kxed_core::TraceContext::to_traceparent)
        {
            merged
                .entry("traceparent".to_owned())
                .or_insert(traceparent);
        }
        merged.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::plugin::AppState;
    use kxed_core::{GuardName, Identity, TenantId};

    #[test]
    fn mesh_client_captures_tenant_request_id_and_deadline_from_ctx() {
        let state = AppState::default();
        let deadline = Instant::now() + Duration::from_millis(80);
        let req_ctx = RequestContext::with_deadline("req-mesh-1", state, deadline);
        let guard = GuardName::new("user").unwrap();
        let identity = Identity::new(guard, "u-1", "session")
            .unwrap()
            .with_tenant("acme")
            .unwrap();
        req_ctx.set_identity(Arc::new(identity)).unwrap();
        let app_ctx = AppCtx::with_request(req_ctx);

        let peer = MeshClient::new(None, &app_ctx).peer("billing");
        let meta: BTreeMap<_, _> = peer.build_meta("orders").into_iter().collect();
        assert_eq!(meta.get("x-caller-app").map(String::as_str), Some("orders"));
        assert_eq!(
            meta.get("x-request-id").map(String::as_str),
            Some("req-mesh-1")
        );
        assert_eq!(meta.get(META_TENANT_ID).map(String::as_str), Some("acme"));

        let effective = peer
            .effective_timeout("charge", Duration::from_secs(30))
            .unwrap();
        assert!(effective <= Duration::from_millis(80));
    }

    #[test]
    fn mesh_client_prefers_explicit_tenant_and_rejects_expired_deadline() {
        let base = AppCtx::new(AppState::default());
        let req_ctx = RequestContext::new("req-mesh-2", AppState::default());
        let expired = Instant::now()
            .checked_sub(Duration::from_millis(10))
            .unwrap_or_else(Instant::now);
        let app_ctx = base
            .rescoped(req_ctx, Some(TenantId::trusted("explicit-t").unwrap()))
            .with_deadline(expired);

        let peer = MeshClient::new(None, &app_ctx).peer("billing");
        let meta: BTreeMap<_, _> = peer.build_meta("orders").into_iter().collect();
        assert_eq!(
            meta.get(META_TENANT_ID).map(String::as_str),
            Some("explicit-t")
        );
        let err = peer
            .effective_timeout("charge", Duration::from_secs(30))
            .unwrap_err();
        assert!(matches!(err, MeshError::Timeout { .. }));
    }
}
