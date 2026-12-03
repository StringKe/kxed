use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::registry::MeshRegistry;
use crate::mesh::stream::MeshStream;
use crate::mesh::types::{MeshBroadcastFailure, MeshBroadcastReport, MeshPeerInfo};
use kxed_core::AppCtx;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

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
}

impl MeshClient {
    pub(crate) fn new(runtime: Option<Arc<MeshRuntime>>, ctx: &AppCtx) -> Self {
        let request_id = ctx.request_context().map(|req| req.request_id().to_owned());
        Self {
            runtime,
            request_id,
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
}

/// 面向特定目标服务的调用构造器，支持定向实例、自定义超时与元数据透传。
#[derive(Clone)]
pub struct MeshPeerClient {
    runtime: Option<Arc<MeshRuntime>>,
    peer_slug: String,
    instance_id: Option<String>,
    timeout: Option<Duration>,
    request_id: Option<String>,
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
        let timeout = self.timeout.unwrap_or(rt.default_call_timeout);
        let meta = self.build_meta(&rt.local_slug);
        let reply_bytes = session.call(method, payload, timeout, meta).await?;
        decode_payload(&reply_bytes)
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
        let timeout = self.timeout.unwrap_or(rt.default_call_timeout);
        let meta = self.build_meta(&rt.local_slug);
        session.notify(topic, payload, false, timeout, meta).await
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
        let timeout = self.timeout.unwrap_or(rt.default_call_timeout);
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
        let timeout = self.timeout.unwrap_or(rt.default_call_timeout);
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

    fn build_meta(&self, local_slug: &str) -> Vec<(String, String)> {
        let mut merged = self.meta.clone();
        merged
            .entry("x-caller-app".to_owned())
            .or_insert_with(|| local_slug.to_owned());
        if let Some(request_id) = &self.request_id {
            merged
                .entry("x-request-id".to_owned())
                .or_insert_with(|| request_id.clone());
        }
        if let Some(traceparent) = current_traceparent() {
            merged
                .entry("traceparent".to_owned())
                .or_insert(traceparent);
        }
        merged.into_iter().collect()
    }
}

fn current_traceparent() -> Option<String> {
    let trace = kxed_core::trace::current()?;
    Some(format!(
        "00-{}-{}-{:02x}",
        encode_hex(&trace.trace_id),
        encode_hex(&trace.span_id),
        trace.flags
    ))
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}
