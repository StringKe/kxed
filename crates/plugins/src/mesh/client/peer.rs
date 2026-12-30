use super::{META_TENANT_ID, MeshRuntime};
use crate::mesh::delegation::{META_ACTOR_ID, META_ON_BEHALF_OF, MeshDelegation};
use crate::mesh::error::MeshError;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::stream::MeshStream;
use crate::mesh::trace::record_mesh;
use crate::mesh::types::{MeshBroadcastFailure, MeshBroadcastReport};
use futures_util::stream::{self, StreamExt as _};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `broadcast` / `broadcast_all` 扇出通知的默认并发度。
pub const DEFAULT_BROADCAST_CONCURRENCY: usize = 16;

const MAX_BROADCAST_CONCURRENCY: usize = 256;

/// 面向特定目标服务的调用构造器，支持定向实例、自定义超时、并发度与元数据透传。
#[derive(Clone)]
pub struct MeshPeerClient {
    pub(super) runtime: Option<Arc<MeshRuntime>>,
    pub(super) peer_slug: String,
    pub(super) instance_id: Option<String>,
    pub(super) timeout: Option<Duration>,
    pub(super) concurrency: Option<usize>,
    pub(super) request_id: Option<String>,
    pub(super) tenant_id: Option<String>,
    pub(super) deadline: Option<Instant>,
    pub(super) meta: BTreeMap<String, String>,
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

    /// 覆盖 `broadcast` / `broadcast_all` 扇出通知的最大并发度（钳制在 `1..=256`，默认 `16`）。
    #[must_use]
    pub fn concurrency(mut self, max_concurrency: usize) -> Self {
        self.concurrency = Some(max_concurrency.clamp(1, MAX_BROADCAST_CONCURRENCY));
        self
    }

    /// 附加透传给对端 `MeshCaller::meta` 的自定义键值对。
    #[must_use]
    pub fn with_meta(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.meta.insert(key.into(), value.into());
        self
    }

    /// 声明本次调用代表目标资产主 `owner_app` 发起（经 `MeshFrame.meta` 透传，供对端 `MeshCaller::delegation` / `resolve_scope` 校验）。
    #[must_use]
    pub fn on_behalf_of(mut self, owner_app: impl Into<String>, actor_id: Option<i64>) -> Self {
        let owner = owner_app.into();
        let trimmed = owner.trim();
        if !trimmed.is_empty() {
            self.meta
                .insert(META_ON_BEHALF_OF.to_owned(), trimmed.to_owned());
        }
        if let Some(id) = actor_id {
            self.meta.insert(META_ACTOR_ID.to_owned(), id.to_string());
        }
        self
    }

    /// 透传已有的 [`MeshDelegation`] 上下文到 `MeshFrame.meta`。
    #[must_use]
    pub fn with_delegation(mut self, delegation: Option<&MeshDelegation>) -> Self {
        if let Some(d) = delegation {
            if let Some(owner) = d.normalized_on_behalf_of() {
                self.meta
                    .insert(META_ON_BEHALF_OF.to_owned(), owner.to_owned());
            }
            if let Some(id) = d.actor_id {
                self.meta.insert(META_ACTOR_ID.to_owned(), id.to_string());
            }
        }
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
        let res = session.call(method, payload, timeout, meta).await;
        record_mesh("mesh.call", &self.peer_slug, method, started, res.is_err());
        decode_payload(&res?)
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
        record_mesh("mesh.notify", &self.peer_slug, topic, started, res.is_err());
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
        let started = Instant::now();
        let res = session.notify(topic, payload, true, timeout, meta).await;
        record_mesh(
            "mesh.notify_ack",
            &self.peer_slug,
            topic,
            started,
            res.is_err(),
        );
        res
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

    /// 将异步通知无 `Ack` 扇出到目标服务的全部健康非排水实例（有界并发、自动跳过排水实例）。
    pub async fn broadcast<Evt: Serialize>(
        &self,
        topic: &str,
        evt: &Evt,
    ) -> Result<MeshBroadcastReport, MeshError> {
        self.broadcast_inner(topic, evt, false).await
    }

    /// 将异步通知扇出到目标服务的全部健康非排水实例并等待各实例 `Ack` 汇总结果（有界并发、共享总截止预算）。
    pub async fn broadcast_all<Evt: Serialize>(
        &self,
        topic: &str,
        evt: &Evt,
    ) -> Result<MeshBroadcastReport, MeshError> {
        self.broadcast_inner(topic, evt, true).await
    }

    async fn broadcast_inner<Evt: Serialize>(
        &self,
        topic: &str,
        evt: &Evt,
        ack: bool,
    ) -> Result<MeshBroadcastReport, MeshError> {
        if self.instance_id.is_some() {
            return Err(MeshError::Config {
                message: "broadcast/broadcast_all cannot be combined with .instance()".to_owned(),
            });
        }
        let rt = self.require_runtime()?;
        let payload = encode_payload(evt)?;
        let healthy = rt.registry.healthy_instances_of(&self.peer_slug)?;
        let timeout = self.effective_timeout(topic, rt.default_call_timeout)?;
        let started = Instant::now();
        let deadline = started + timeout;
        let meta = self.build_meta(&rt.local_slug);
        let total = healthy.sessions.len();
        let skipped_draining = healthy.skipped_draining;
        let concurrency = self
            .concurrency
            .unwrap_or(DEFAULT_BROADCAST_CONCURRENCY)
            .clamp(1, MAX_BROADCAST_CONCURRENCY);

        let peer_slug = self.peer_slug.clone();
        let outcomes: Vec<(String, Result<(), MeshError>)> =
            stream::iter(healthy.sessions.into_iter().map(|session| {
                let payload = payload.clone();
                let meta = meta.clone();
                let topic = topic.to_owned();
                let peer_slug = peer_slug.clone();
                async move {
                    let instance_id = session.instance_id().to_owned();
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return (
                            instance_id,
                            Err(MeshError::Timeout {
                                peer: peer_slug,
                                method: topic,
                            }),
                        );
                    }
                    let res = session.notify(&topic, payload, ack, remaining, meta).await;
                    (instance_id, res)
                }
            }))
            .buffer_unordered(concurrency)
            .collect()
            .await;

        let mut delivered = 0usize;
        let mut failed = Vec::new();
        for (instance_id, res) in outcomes {
            match res {
                Ok(()) => delivered += 1,
                Err(error) => failed.push(MeshBroadcastFailure { instance_id, error }),
            }
        }
        failed.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));

        if !failed.is_empty() {
            metrics::counter!(
                "kxed_mesh_broadcast_failure_total",
                "peer" => self.peer_slug.clone(),
                "topic" => topic.to_owned(),
            )
            .increment(failed.len() as u64);
        }
        let op = if ack {
            "mesh.broadcast_all"
        } else {
            "mesh.broadcast"
        };
        record_mesh(op, &self.peer_slug, topic, started, !failed.is_empty());

        Ok(MeshBroadcastReport {
            total,
            delivered,
            skipped_draining,
            failed,
        })
    }

    fn require_runtime(&self) -> Result<&Arc<MeshRuntime>, MeshError> {
        self.runtime.as_ref().ok_or(MeshError::NotRegistered)
    }

    pub(super) fn effective_timeout(
        &self,
        method: &str,
        default: Duration,
    ) -> Result<Duration, MeshError> {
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

    pub(super) fn build_meta(&self, local_slug: &str) -> Vec<(String, String)> {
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
