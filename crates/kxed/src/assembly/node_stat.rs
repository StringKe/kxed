//! management `GET /stat` 的路由，以及 `?cluster=1` 时经 Fabric 向各成员收集快照。
//! Fabric 只在 facade 内部使用：成员标识只以十六进制出现在 JSON 里，应用拿不到 NodeId。

use super::mailbox::MailboxRouter;
use super::{RuntimeViewPlugin, RuntimeViewState};
use crate::plugin::{PluginError, PluginId, PluginResult};
use crate::protocol::http::stat::{node_stat, process_started, ClusterNode, ClusterStat, NodeStat};
use crate::runtime::Runtime;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::future::join_all;
use kxed_core::ConfigRepository;
use kxed_runtime::fabric::{AskError, AskHandlerError, Dest, FabricHandle, NodeId, KIND_NODE_STAT};
use parking_lot::Mutex;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// 低于 operations 端点 5s 的超时：慢成员记 ERROR，其余成员的快照照常返回。
const MEMBER_DEADLINE: Duration = Duration::from_secs(2);
const COLLECTING: &str =
    "another cluster stat collection is in progress on this node; retry shortly";

#[derive(Clone)]
struct StatSource {
    runtime: Weak<Runtime>,
    cluster_id: Arc<str>,
    /// `?cluster=1` 一次向全部成员各发一条 ask；management 端点没有认证，同时只放行一次收集，否则一个节点上的并发请求会放大成对全集群控制面的压力。
    collecting: Arc<Semaphore>,
}

impl StatSource {
    fn new(runtime: &Arc<Runtime>) -> PluginResult<Self> {
        process_started();
        let repository = runtime.plugin_state.require::<ConfigRepository>()?;
        let fabric = kxed_runtime::fabric::FabricSettings::from_repository(&repository)
            .map_err(|error| PluginError::message(error.to_string()))?;
        Ok(Self {
            runtime: Arc::downgrade(runtime),
            cluster_id: Arc::from(fabric.cluster_id),
            collecting: Arc::new(Semaphore::new(1)),
        })
    }

    fn local(&self) -> Option<(NodeStat, FabricHandle)> {
        let runtime = self.runtime.upgrade()?;
        Some((
            node_stat(&runtime, &self.cluster_id),
            runtime.fabric.clone(),
        ))
    }
}

/// 只挂在分离的 management 监听上；runtime 只借用到本机快照算完，收集成员期间不持有它。
pub(super) fn router(runtime: &Arc<Runtime>) -> PluginResult<Router> {
    Ok(Router::new()
        .route("/stat", get(stat))
        .with_state(StatSource::new(runtime)?))
}

#[derive(serde::Deserialize)]
struct StatQuery {
    cluster: Option<u8>,
}

async fn stat(State(source): State<StatSource>, Query(query): Query<StatQuery>) -> Response {
    let Some((local, fabric)) = source.local() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "runtime closed").into_response();
    };
    if query.cluster != Some(1) {
        return Json(local).into_response();
    }
    let Ok(_collecting) = source.collecting.try_acquire() else {
        return (StatusCode::TOO_MANY_REQUESTS, COLLECTING).into_response();
    };
    Json(collect(&fabric, local).await).into_response()
}

/// 对当前 membership 的每个成员并发 ask，本机直接用已算好的快照。
async fn collect(fabric: &FabricHandle, local: NodeStat) -> ClusterStat {
    let local_id = fabric.local_id();
    let collected_by = local.node.clone();
    let mut local = Some(local);
    let members = fabric.live_nodes().into_iter().map(|node| {
        let own = if node == local_id { local.take() } else { None };
        let fabric = fabric.clone();
        async move {
            let stat = match own {
                Some(stat) => Ok(stat),
                None => ask(&fabric, node).await,
            };
            match stat {
                Ok(stat) => ClusterNode {
                    node: node.hex(),
                    stat: Some(stat),
                    error: None,
                },
                Err(error) => ClusterNode {
                    node: node.hex(),
                    stat: None,
                    error: Some(error),
                },
            }
        }
    });
    ClusterStat {
        collected_by,
        nodes: join_all(members).await,
    }
}

async fn ask(fabric: &FabricHandle, node: NodeId) -> Result<NodeStat, String> {
    let reply = fabric
        .ask(
            Dest::Node(node),
            KIND_NODE_STAT,
            Bytes::new(),
            MEMBER_DEADLINE,
        )
        .await
        .map_err(describe)?;
    serde_json::from_slice(&reply).map_err(|error| format!("invalid snapshot: {error}"))
}

fn describe(error: AskError) -> String {
    match error {
        AskError::Handler(reason) => String::from_utf8_lossy(&reason).into_owned(),
        AskError::NoRoute => "the member has no handler for stat requests yet".to_owned(),
        other => format!("{other:?}"),
    }
}

/// `KIND_NODE_STAT` 的应答端：只读进程内计数，在 mailbox 回调里同步算完。
/// 每个节点各自可以发起一次收集，所以 `REPLY_REUSE` 内的请求复用同一份快照：成员侧的扫描频率不随发起收集的节点数增长。
pub(super) fn register_route(router: &mut MailboxRouter, view: &RuntimeViewState) -> PluginResult {
    let source = StatSource::new(&view.runtime)?;
    let replies = ReplyCache::new(REPLY_REUSE);
    router.register_ask(
        KIND_NODE_STAT,
        PluginId::of::<RuntimeViewPlugin>(),
        move |_envelope| {
            let reply = replies.get(Instant::now(), || snapshot(&source));
            Box::pin(async move { reply })
        },
    )
}

fn snapshot(source: &StatSource) -> Result<Bytes, AskHandlerError> {
    let (stat, _) = source
        .local()
        .ok_or_else(|| AskHandlerError::Handler(Bytes::from_static(b"runtime closed")))?;
    serde_json::to_vec(&stat)
        .map(Bytes::from)
        .map_err(|error| AskHandlerError::Handler(Bytes::from(error.to_string())))
}

const REPLY_REUSE: Duration = Duration::from_secs(1);

/// 一段时间内原样复用上一份已编码的应答。重算在锁内进行：同时到达的请求等第一份算完再复用，不各算一次。
struct ReplyCache {
    reuse: Duration,
    last: Mutex<Option<(Instant, Bytes)>>,
}

impl ReplyCache {
    fn new(reuse: Duration) -> Self {
        Self {
            reuse,
            last: Mutex::new(None),
        }
    }

    /// 失败的结果不缓存，下一次请求照常重算。
    fn get(
        &self,
        now: Instant,
        build: impl FnOnce() -> Result<Bytes, AskHandlerError>,
    ) -> Result<Bytes, AskHandlerError> {
        let mut last = self.last.lock();
        if let Some((at, reply)) = last.as_ref() {
            if now.saturating_duration_since(*at) < self.reuse {
                return Ok(reply.clone());
            }
        }
        let reply = build()?;
        *last = Some((now, reply.clone()));
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::boot_runtime;
    use kxed_core::testing::UNTESTED_DEADLINE;
    use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;

    async fn status(source: &StatSource, cluster: Option<u8>) -> StatusCode {
        stat(State(source.clone()), Query(StatQuery { cluster }))
            .await
            .status()
    }

    /// 收集进行中时再来的 `?cluster=1` 以 429 拒绝；本机快照与收集结束后的请求照常应答。
    #[tokio::test]
    async fn one_cluster_collection_runs_at_a_time() {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let runtime = boot_runtime(config, 1, UNTESTED_DEADLINE, None)
            .await
            .expect("runtime");
        let source = StatSource::new(&runtime).expect("source");

        let collecting = source.collecting.clone().try_acquire_owned().expect("idle");
        assert_eq!(
            status(&source, Some(1)).await,
            StatusCode::TOO_MANY_REQUESTS
        );
        assert_eq!(status(&source, None).await, StatusCode::OK);
        drop(collecting);
        assert_eq!(status(&source, Some(1)).await, StatusCode::OK);
        runtime.shutdown().await.expect("shutdown");
    }

    /// 窗口内的请求拿到同一份应答且不重算，窗口过后重算；失败不进缓存。
    #[test]
    fn replies_are_reused_within_the_window_and_rebuilt_after_it() {
        let cache = ReplyCache::new(Duration::from_secs(1));
        let builds = std::cell::Cell::new(0_u8);
        let build = || {
            builds.set(builds.get() + 1);
            Ok(Bytes::from(vec![builds.get()]))
        };
        let reply = |number: u8| Some(Bytes::from(vec![number]));
        let start = Instant::now();
        assert_eq!(cache.get(start, build).ok(), reply(1));
        let inside = start + Duration::from_millis(999);
        assert_eq!(cache.get(inside, build).ok(), reply(1));
        assert_eq!(builds.get(), 1, "the snapshot was built once");
        let after = start + Duration::from_secs(1);
        assert_eq!(cache.get(after, build).ok(), reply(2));

        let later = after + Duration::from_secs(5);
        let closed = || {
            Err(AskHandlerError::Handler(Bytes::from_static(
                b"runtime closed",
            )))
        };
        assert!(cache.get(later, closed).is_err());
        assert_eq!(cache.get(later, build).ok(), reply(3));
    }
}
