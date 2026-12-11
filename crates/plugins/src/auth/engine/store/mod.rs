//! 统一 Cedar `EntityStore` 抽象与内存后端实现（单机原生开箱即用，不绑定 Mesh）。
//! 承载实体、归属边与持久化策略，所有写操作校验非空理由、禁止自改角色并产出审计事件。

#[cfg(test)]
mod bench;
mod cedar_codec;
mod memory;
mod memory_sync;

pub(crate) use cedar_codec::{
    build_cedar_context, build_cedar_entities, parse_action_uid, to_cedar_uid,
};
pub use memory::MemoryEntityStore;

use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, AuthzError, BoxFuture, EntityUid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// 实体生命周期状态（支持角色平滑弃用与平移）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityStatus {
    #[default]
    Active,
    Deprecated {
        replaced_by: Option<EntityUid>,
    },
}

/// 持久化实体记录（主体、角色、组或资源快照）。
/// 参与 Cedar 求值的强类型属性存 `attrs`；展示/辅助字段存 `metadata_json`，不参与求值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEntity {
    pub uid: EntityUid,
    pub attrs: BTreeMap<String, AttrValue>,
    #[serde(default = "default_metadata_json")]
    pub metadata_json: String,
    pub parents: BTreeSet<EntityUid>,
    pub status: EntityStatus,
}

fn default_metadata_json() -> String {
    "{}".to_owned()
}

impl StoredEntity {
    pub fn new(uid: EntityUid) -> Self {
        Self {
            uid,
            attrs: BTreeMap::new(),
            metadata_json: default_metadata_json(),
            parents: BTreeSet::new(),
            status: EntityStatus::Active,
        }
    }

    #[must_use]
    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
        self
    }

    /// 整体设置不参与 Cedar 求值的展示/辅助元数据 JSON（自动序列化为 JSON 字符串，兼容 SQL 与 Postcard Mesh 传输）。
    #[must_use]
    pub fn with_metadata_json(mut self, metadata: serde_json::Value) -> Self {
        self.metadata_json = serde_json::to_string(&metadata).unwrap_or_else(|_| "{}".to_owned());
        self
    }

    /// 解析 `metadata_json` 为 `serde_json::Value`（非法 JSON 时回落为空对象 `{}`）。
    pub fn metadata_value(&self) -> serde_json::Value {
        serde_json::from_str(&self.metadata_json)
            .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::new()))
    }

    /// 向 `metadata_json` 对象中写入单个辅助字段（不进入 Cedar 实体属性，也不参与求值）。
    #[must_use]
    pub fn with_metadata_field(
        mut self,
        key: impl Into<String>,
        value: impl Into<serde_json::Value>,
    ) -> Self {
        let mut parsed = self.metadata_value();
        if !parsed.is_object() {
            parsed = serde_json::Value::Object(serde_json::Map::new());
        }
        if let Some(obj) = parsed.as_object_mut() {
            obj.insert(key.into(), value.into());
        }
        self.metadata_json = serde_json::to_string(&parsed).unwrap_or_else(|_| "{}".to_owned());
        self
    }

    #[must_use]
    pub fn with_parent(mut self, parent: EntityUid) -> Self {
        self.parents.insert(parent);
        self
    }

    #[must_use]
    pub fn with_status(mut self, status: EntityStatus) -> Self {
        self.status = status;
        self
    }
}

/// 成员归属或角色授予边（携带 TTL 与授予来源治理字段）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEdge {
    pub child: EntityUid,
    pub parent: EntityUid,
    /// 可空过期时间（UTC 微秒）；`None` 表示永不过期。
    pub expires_at_us: Option<i64>,
    pub granted_by_type: String,
    pub granted_by_id: String,
    pub reason: String,
}

impl StoredEdge {
    pub fn new(
        child: EntityUid,
        parent: EntityUid,
        actor: &Actor,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            child,
            parent,
            expires_at_us: None,
            granted_by_type: actor.entity_type().to_owned(),
            granted_by_id: actor.entity_id().unwrap_or("system").to_owned(),
            reason: reason.into(),
        }
    }

    #[must_use]
    pub fn with_expires_at_us(mut self, expires_at_us: i64) -> Self {
        self.expires_at_us = Some(expires_at_us);
        self
    }

    pub fn is_expired(&self, now_us: i64) -> bool {
        self.expires_at_us.is_some_and(|exp| exp <= now_us)
    }
}

/// 持久化策略记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPolicy {
    pub id: String,
    pub source: String,
    pub revision: u64,
    pub enabled: bool,
}

/// 实体、边与策略的同步快照（支持全量与增量同步）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreDelta {
    pub revision: u64,
    #[serde(default)]
    pub is_full: bool,
    #[serde(default)]
    pub entities: Vec<StoredEntity>,
    #[serde(default)]
    pub edges: Vec<StoredEdge>,
    #[serde(default)]
    pub policies: Vec<StoredPolicy>,
    #[serde(default)]
    pub deleted_entities: Vec<EntityUid>,
    #[serde(default)]
    pub deleted_edges: Vec<(EntityUid, EntityUid)>,
}

/// 统一实体与策略存储契约（支持 Memory / SQL / Redis 后端）。
pub trait EntityStore: Send + Sync + 'static {
    /// 加载一组根实体及其全部未过期父实体闭包。
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>>;

    /// 写入或更新实体，并记录 `authz_change` 审计。
    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>>;

    /// 删除实体（含关联边），并记录 `authz_change` 审计。
    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>>;

    /// 授予成员归属边（强制校验非空理由与禁止主体修改自身角色/授权边）。
    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>>;

    /// 撤销成员归属边（强制校验非空理由与禁止主体修改自身角色/授权边）。
    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>>;

    /// 列出全部启用的策略。
    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>>;

    /// 写入或更新策略并返回递增版本号 `revision`。
    fn put_policy<'a>(
        &'a self,
        policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>>;

    /// 当前单调递增版本号（供多实例同步对账）。
    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>>;

    /// 已完整安装的 Hub 权威同步水位（与本地投影写入水位分离）。
    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        self.current_revision()
    }

    /// 按实体类型反查全部未删除实体（按 UID 升序返回）。
    fn list_entities_by_type<'a>(
        &'a self,
        entity_type: &'a str,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>>;

    /// 按子实体反查全部未删除且未过期的授权边（按 parent 升序返回）。
    fn list_edges_by_child<'a>(
        &'a self,
        child: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>>;

    /// 按父实体（如角色/组）反查全部未删除且未过期的授权边（按 child 升序返回）。
    fn list_edges_by_parent<'a>(
        &'a self,
        parent: &'a EntityUid,
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEdge>, AuthzError>>;

    /// 导出自 `since_revision` 以来的全量（`since_revision == 0`）或增量快照。
    fn export_delta<'a>(
        &'a self,
        since_revision: u64,
        now_us: i64,
    ) -> BoxFuture<'a, Result<StoreDelta, AuthzError>>;

    /// 将来自 Hub 的全量或增量快照原子应用到本地存储。
    fn apply_delta<'a>(&'a self, delta: &'a StoreDelta) -> BoxFuture<'a, Result<(), AuthzError>>;
}

/// 写前安全断言：禁止空理由，禁止主体修改自身角色或授权边。
pub(crate) fn validate_edge_mutation(
    child: &EntityUid,
    actor: &Actor,
    reason: &str,
) -> Result<(), AuthzError> {
    if reason.trim().is_empty() {
        return Err(AuthzError::Internal(
            "authorization change requires a non-empty reason".to_owned(),
        ));
    }
    if let Some(actor_id) = actor.entity_id() {
        if actor.entity_type() == child.entity_type() && actor_id == child.id() {
            return Err(AuthzError::Forbidden {
                reason: "auth.self_role_mutation_forbidden".to_owned(),
                decision: None,
            });
        }
    }
    Ok(())
}

/// 返回当前 UTC 微秒时间戳。
pub fn now_utc_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}
