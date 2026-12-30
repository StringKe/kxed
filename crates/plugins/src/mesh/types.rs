use crate::mesh::delegation::{
    META_ACTOR_ID, META_ON_BEHALF_OF, MeshDelegation, MeshDelegationGrant, MeshScope,
    MeshScopeError,
};
use crate::mesh::error::MeshError;
use kxed_core::AppCtx;
use std::collections::BTreeMap;

/// 对端连接的建链方向（握手完成后双方完全对等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshDirection {
    /// 对端主动拨号连入本实例。
    Inbound,
    /// 本实例主动拨号连入对端。
    Outbound,
}

impl MeshDirection {
    pub(crate) fn as_label(self) -> &'static str {
        match self {
            Self::Inbound => "inbound",
            Self::Outbound => "outbound",
        }
    }
}

/// 在线对端连接快照，供 `ctx.mesh().peers()` 查询。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshPeerInfo {
    pub slug: String,
    pub instance_id: String,
    pub direction: MeshDirection,
    pub draining: bool,
    pub in_flight: usize,
    pub rtt_ms: Option<u64>,
}

/// 按 `(slug, instance_id)` 聚合的在线对端实例视图，供 `ctx.mesh().instances()` 查询。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshInstanceInfo {
    pub slug: String,
    pub instance_id: String,
    pub connections: usize,
    pub healthy_connections: usize,
    pub draining: bool,
    pub in_flight: usize,
    pub min_rtt_ms: Option<u64>,
}

/// 服务端处理器收到的对端调用方上下文。
#[derive(Clone)]
pub struct MeshCaller {
    pub peer_slug: String,
    pub instance_id: String,
    pub request_id: Option<String>,
    pub traceparent: Option<String>,
    pub meta: BTreeMap<String, String>,
    ctx: AppCtx,
}

impl MeshCaller {
    pub(crate) fn new(
        peer_slug: String,
        instance_id: String,
        meta_pairs: Vec<(String, String)>,
        ctx: AppCtx,
    ) -> Self {
        let mut meta = BTreeMap::new();
        for (k, v) in meta_pairs {
            meta.insert(k, v);
        }
        let request_id = meta.get("x-request-id").cloned();
        let traceparent = meta.get("traceparent").cloned();
        Self {
            peer_slug,
            instance_id,
            request_id,
            traceparent,
            meta,
            ctx,
        }
    }

    /// 返回绑定当前应用的 `AppCtx`，可在处理器内部访问状态或反向调用其他对端。
    pub fn ctx(&self) -> &AppCtx {
        &self.ctx
    }

    /// 从传输层 `MeshFrame.meta` 提取多级委托上下文（`x-kxed-on-behalf-of` / `x-kxed-actor-id`）。
    pub fn delegation(&self) -> Option<MeshDelegation> {
        let on_behalf_of = self
            .meta
            .get(META_ON_BEHALF_OF)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let actor_id = self
            .meta
            .get(META_ACTOR_ID)
            .and_then(|s| s.trim().parse::<i64>().ok());
        if on_behalf_of.is_none() && actor_id.is_none() {
            None
        } else {
            Some(MeshDelegation {
                on_behalf_of,
                actor_id,
            })
        }
    }

    /// 结合传输层已验签的 `peer_slug`、传输层元数据委托（优先）或兼容期请求体回退委托，解析并校验生效的 [`MeshScope`]。
    pub fn resolve_scope<F>(
        &self,
        fallback_delegation: Option<&MeshDelegation>,
        grants: &[MeshDelegationGrant],
        resource_type: &str,
        action: &str,
        is_known_owner: F,
        shared_owner: Option<&str>,
    ) -> Result<MeshScope, MeshScopeError>
    where
        F: Fn(&str) -> bool,
    {
        let meta_delegation = self.delegation();
        let effective = meta_delegation.as_ref().or(fallback_delegation);
        MeshScope::resolve(
            &self.peer_slug,
            effective,
            grants,
            resource_type,
            action,
            is_known_owner,
            shared_owner,
        )
    }
}

impl AsRef<AppCtx> for MeshCaller {
    fn as_ref(&self) -> &AppCtx {
        &self.ctx
    }
}

/// `broadcast_all` 扇出通知的单实例失败记录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshBroadcastFailure {
    pub instance_id: String,
    pub error: MeshError,
}

/// `broadcast` / `broadcast_all` 扇出通知的汇总结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshBroadcastReport {
    pub total: usize,
    pub delivered: usize,
    pub skipped_draining: usize,
    pub failed: Vec<MeshBroadcastFailure>,
}

impl MeshBroadcastReport {
    /// 是否全部目标实例均已送达确认。
    pub fn is_all_delivered(&self) -> bool {
        self.delivered == self.total && self.failed.is_empty()
    }

    /// 是否存在投递失败的实例。
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }

    /// 是否为部分成功（至少 1 个实例送达且存在失败实例）。
    pub fn is_partial(&self) -> bool {
        self.delivered > 0 && !self.failed.is_empty()
    }
}
