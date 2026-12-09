//! 统一 Cedar `EntityStore` 抽象与内存后端实现（单机原生开箱即用，不绑定 Mesh）。
//!
//! 承载主体、角色、组、资源属性、带到期时间的成员归属边以及持久化策略集；
//! 所有写操作强制校验非空 `reason`、禁止主体修改自身角色/授权边，并同步产出 `authz_change` 审计事件。

use crate::auth::engine::audit::{AuthzAuditSink, TracingAuthzAuditSink};
use cedar_policy::{
    Context, Entities, Entity, EntityId, EntityTypeName, EntityUid as CedarEntityUid,
    RestrictedExpression, Schema,
};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AttrValue, AuthContext, AuthzError, BoxFuture, EntityUid};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::Arc;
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEntity {
    pub uid: EntityUid,
    pub attrs: BTreeMap<String, AttrValue>,
    pub parents: BTreeSet<EntityUid>,
    pub status: EntityStatus,
}

impl StoredEntity {
    pub fn new(uid: EntityUid) -> Self {
        Self {
            uid,
            attrs: BTreeMap::new(),
            parents: BTreeSet::new(),
            status: EntityStatus::Active,
        }
    }

    #[must_use]
    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.insert(key.into(), value.into());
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

#[derive(Default)]
struct MemoryState {
    entities: HashMap<EntityUid, StoredEntity>,
    edges: HashMap<(EntityUid, EntityUid), StoredEdge>,
    policies: BTreeMap<String, StoredPolicy>,
    revision: u64,
}

/// 单机原生内存 `EntityStore`，线程安全、零外部依赖，适合测试与轻量部署。
pub struct MemoryEntityStore {
    state: RwLock<MemoryState>,
    audit: Arc<dyn AuthzAuditSink>,
}

impl Default for MemoryEntityStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryEntityStore {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(MemoryState::default()),
            audit: Arc::new(TracingAuthzAuditSink),
        }
    }

    pub fn with_audit_sink(mut self, audit: Arc<dyn AuthzAuditSink>) -> Self {
        self.audit = audit;
        self
    }

    /// 便捷同步插入实体（供单机初始化与测试夹具使用，不走异步）。
    pub fn insert_entity_sync(&self, entity: StoredEntity) {
        let mut guard = self.state.write();
        guard.revision += 1;
        guard.entities.insert(entity.uid.clone(), entity);
    }

    /// 便捷同步插入边（供测试夹具使用）。
    pub fn insert_edge_sync(&self, edge: StoredEdge) {
        let mut guard = self.state.write();
        guard.revision += 1;
        guard
            .edges
            .insert((edge.child.clone(), edge.parent.clone()), edge);
    }
}

impl EntityStore for MemoryEntityStore {
    fn load_closure<'a>(
        &'a self,
        roots: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredEntity>, AuthzError>> {
        Box::pin(async move {
            let guard = self.state.read();
            let mut visited: HashSet<EntityUid> = HashSet::new();
            let mut queue: VecDeque<EntityUid> = roots.iter().cloned().collect();
            let mut result = Vec::new();

            while let Some(uid) = queue.pop_front() {
                if !visited.insert(uid.clone()) {
                    continue;
                }
                let mut entity = guard
                    .entities
                    .get(&uid)
                    .cloned()
                    .unwrap_or_else(|| StoredEntity::new(uid.clone()));

                // 合并未过期的授权边作为父实体。
                for ((child, parent), edge) in &guard.edges {
                    if child == &uid && !edge.is_expired(now_us) {
                        entity.parents.insert(parent.clone());
                    }
                }
                for parent in &entity.parents {
                    if !visited.contains(parent) {
                        queue.push_back(parent.clone());
                    }
                }
                result.push(entity);
            }
            Ok(result)
        })
    }

    fn upsert_entity<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let (before, change_kind) = {
                let mut guard = self.state.write();
                guard.revision += 1;
                let prev = guard.entities.insert(entity.uid.clone(), entity.clone());
                let kind = if prev.is_some() {
                    AuthzChangeKind::EntityUpdated
                } else {
                    AuthzChangeKind::EntityCreated
                };
                (prev, kind)
            };

            if let Ok(mut event) =
                AuthzChangeEvent::new(change_kind, actor, entity.uid.clone(), reason)
            {
                if let Some(prev) = before {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                if let Ok(val) = serde_json::to_value(&entity) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn delete_entity<'a>(
        &'a self,
        uid: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let prev = {
                let mut guard = self.state.write();
                guard.revision += 1;
                guard
                    .edges
                    .retain(|(child, parent), _| child != uid && parent != uid);
                guard.entities.remove(uid)
            };

            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EntityDeleted, actor, uid.clone(), reason)
            {
                if let Some(prev) = prev {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn grant_edge<'a>(
        &'a self,
        edge: StoredEdge,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            validate_edge_mutation(&edge.child, actor, reason)?;
            {
                let mut guard = self.state.write();
                guard.revision += 1;
                guard
                    .edges
                    .insert((edge.child.clone(), edge.parent.clone()), edge.clone());
            }
            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, edge.child.clone(), reason)
            {
                if let Ok(val) = serde_json::to_value(&edge) {
                    event = event.with_after(val);
                }
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn revoke_edge<'a>(
        &'a self,
        child: &'a EntityUid,
        parent: &'a EntityUid,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        Box::pin(async move {
            validate_edge_mutation(child, actor, reason)?;
            let prev = {
                let mut guard = self.state.write();
                guard.revision += 1;
                guard.edges.remove(&(child.clone(), parent.clone()))
            };
            if let Ok(mut event) =
                AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, child.clone(), reason)
            {
                if let Some(prev) = prev {
                    if let Ok(val) = serde_json::to_value(prev) {
                        event = event.with_before(val);
                    }
                }
                self.audit.record_change(event);
            }
            Ok(())
        })
    }

    fn list_policies<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredPolicy>, AuthzError>> {
        Box::pin(async move {
            let guard = self.state.read();
            Ok(guard
                .policies
                .values()
                .filter(|p| p.enabled)
                .cloned()
                .collect())
        })
    }

    fn put_policy<'a>(
        &'a self,
        mut policy: StoredPolicy,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move {
            if reason.trim().is_empty() {
                return Err(AuthzError::Internal(
                    "authorization change requires a non-empty reason".to_owned(),
                ));
            }
            let (rev, prev) = {
                let mut guard = self.state.write();
                guard.revision += 1;
                policy.revision = guard.revision;
                let prev = guard.policies.insert(policy.id.clone(), policy.clone());
                (guard.revision, prev)
            };

            if let Ok(target) = EntityUid::new("Policy", policy.id.clone()) {
                if let Ok(mut event) =
                    AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason)
                {
                    if let Some(prev) = prev {
                        if let Ok(val) = serde_json::to_value(prev) {
                            event = event.with_before(val);
                        }
                    }
                    if let Ok(val) = serde_json::to_value(&policy) {
                        event = event.with_after(val);
                    }
                    self.audit.record_change(event);
                }
            }
            Ok(rev)
        })
    }

    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async move { Ok(self.state.read().revision) })
    }
}

/// 将 `kxed_core::auth::EntityUid` 转为 `cedar_policy::EntityUid`。
pub(crate) fn to_cedar_uid(uid: &EntityUid) -> Result<CedarEntityUid, AuthzError> {
    let ty = EntityTypeName::from_str(uid.entity_type()).map_err(|err| {
        AuthzError::InvalidEntityUid(format!("invalid Cedar entity type `{}`: {err}", uid.entity_type()))
    })?;
    let id = EntityId::from_str(uid.id()).map_err(|err| {
        AuthzError::InvalidEntityUid(format!("invalid Cedar entity id `{}`: {err}", uid.id()))
    })?;
    Ok(CedarEntityUid::from_type_name_and_id(ty, id))
}

/// 将 `action` 字符串解析为 `cedar_policy::EntityUid`。
///
/// 支持三种常见写法：
/// - 标准 Cedar UID，如 `Record::Action::"Delete"` 或 `Action::"View"`
/// - 命名空间动作 ID，如 `Record::Delete` -> `Record::Action::"Delete"`
/// - 裸动作名，如 `View` -> `Action::"View"`
pub(crate) fn parse_action_uid(action: &str) -> Result<CedarEntityUid, AuthzError> {
    if action.contains("::\"") {
        return CedarEntityUid::from_str(action).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid Cedar action `{action}`: {err}"))
        });
    }
    if let Some((ns, name)) = action.rsplit_once("::") {
        let ty = EntityTypeName::from_str(&format!("{ns}::Action")).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid action namespace `{ns}`: {err}"))
        })?;
        let id = EntityId::from_str(name).map_err(|err| {
            AuthzError::InvalidEntityUid(format!("invalid action name `{name}`: {err}"))
        })?;
        return Ok(CedarEntityUid::from_type_name_and_id(ty, id));
    }
    let ty = EntityTypeName::from_str("Action").expect("Action is valid");
    let id = EntityId::from_str(action).map_err(|err| {
        AuthzError::InvalidEntityUid(format!("invalid action name `{action}`: {err}"))
    })?;
    Ok(CedarEntityUid::from_type_name_and_id(ty, id))
}

/// 将 `kxed_core::auth::AttrValue` 转为 `cedar_policy::RestrictedExpression`。
pub(crate) fn attr_to_restricted_expr(val: &AttrValue) -> Result<Option<RestrictedExpression>, AuthzError> {
    match val {
        AttrValue::Null => Ok(None),
        AttrValue::Bool(b) => Ok(Some(RestrictedExpression::new_bool(*b))),
        AttrValue::Int(n) => Ok(Some(RestrictedExpression::new_long(*n))),
        AttrValue::String(s) => Ok(Some(RestrictedExpression::new_string(s.clone()))),
        AttrValue::Entity(uid) => Ok(Some(RestrictedExpression::new_entity_uid(to_cedar_uid(uid)?))),
        AttrValue::Set(items) => {
            let mut exprs = Vec::with_capacity(items.len());
            for item in items {
                if let Some(expr) = attr_to_restricted_expr(item)? {
                    exprs.push(expr);
                }
            }
            Ok(Some(RestrictedExpression::new_set(exprs)))
        }
    }
}

/// 将加载出的 `StoredEntity` 列表构造为 `cedar_policy::Entities`。
pub(crate) fn build_cedar_entities(
    stored: &[StoredEntity],
    schema: Option<&Schema>,
) -> Result<Entities, AuthzError> {
    let mut cedar_entities = Vec::with_capacity(stored.len());
    for item in stored {
        let uid = to_cedar_uid(&item.uid)?;
        let mut attrs = HashMap::with_capacity(item.attrs.len());
        for (k, v) in &item.attrs {
            if let Some(expr) = attr_to_restricted_expr(v)? {
                attrs.insert(k.clone(), expr);
            }
        }
        let mut parents = HashSet::with_capacity(item.parents.len());
        for p in &item.parents {
            parents.insert(to_cedar_uid(p)?);
        }
        let entity = Entity::new(uid, attrs, parents)
            .map_err(|err| AuthzError::Internal(format!("failed to construct Cedar entity: {err}")))?;
        cedar_entities.push(entity);
    }
    Entities::from_entities(cedar_entities, schema)
        .map_err(|err| AuthzError::Schema(format!("Cedar entities failed schema validation: {err}")))
}

/// 将 `AuthContext` 与当前 `action_id` 转为 `cedar_policy::Context`。
pub(crate) fn build_cedar_context(
    auth_ctx: &AuthContext,
    action_id: &str,
    schema_action: Option<(&Schema, &CedarEntityUid)>,
) -> Result<Context, AuthzError> {
    let mut map: HashMap<String, RestrictedExpression> = HashMap::new();
    map.insert(
        "action_id".to_owned(),
        RestrictedExpression::new_string(action_id.to_owned()),
    );
    map.insert(
        "is_restricted_token".to_owned(),
        RestrictedExpression::new_bool(auth_ctx.is_restricted_token),
    );
    let abilities: Vec<RestrictedExpression> = auth_ctx
        .token_abilities
        .iter()
        .map(|s| RestrictedExpression::new_string(s.clone()))
        .collect();
    map.insert(
        "token_abilities".to_owned(),
        RestrictedExpression::new_set(abilities),
    );
    map.insert(
        "is_cookie_session".to_owned(),
        RestrictedExpression::new_bool(auth_ctx.is_cookie_session),
    );

    if let Some(tenant) = &auth_ctx.tenant {
        map.insert(
            "tenant".to_owned(),
            RestrictedExpression::new_string(tenant.clone()),
        );
    }
    if let Some(recent) = &auth_ctx.recent_auth {
        let mut rec = HashMap::new();
        rec.insert(
            "verified".to_owned(),
            RestrictedExpression::new_bool(recent.verified),
        );
        rec.insert(
            "age_secs".to_owned(),
            RestrictedExpression::new_long(recent.age_secs.min(i64::MAX as u64) as i64),
        );
        rec.insert(
            "factor".to_owned(),
            RestrictedExpression::new_string(recent.factor.clone()),
        );
        let rec_expr = RestrictedExpression::new_record(rec).map_err(|err| {
            AuthzError::Internal(format!("failed to build recent_auth context record: {err}"))
        })?;
        map.insert("recent_auth".to_owned(), rec_expr);
    }
    if let Some(impersonator) = &auth_ctx.impersonator {
        map.insert(
            "impersonator".to_owned(),
            RestrictedExpression::new_string(impersonator.to_string()),
        );
    }
    if let Some(on_behalf_of) = &auth_ctx.on_behalf_of {
        map.insert(
            "on_behalf_of".to_owned(),
            RestrictedExpression::new_string(on_behalf_of.to_string()),
        );
    }
    if let Some(scheme) = &auth_ctx.auth_scheme {
        map.insert(
            "auth_scheme".to_owned(),
            RestrictedExpression::new_string(scheme.clone()),
        );
    }
    if let Some(ip) = auth_ctx.client_ip {
        map.insert(
            "client_ip".to_owned(),
            RestrictedExpression::new_string(ip.to_string()),
        );
    }
    if let Some(cred_id) = &auth_ctx.credential_id {
        map.insert(
            "credential_id".to_owned(),
            RestrictedExpression::new_string(cred_id.clone()),
        );
    }
    if let Some(req_id) = &auth_ctx.request_id {
        map.insert(
            "request_id".to_owned(),
            RestrictedExpression::new_string(req_id.clone()),
        );
    }
    for (k, v) in &auth_ctx.extra {
        if let Some(expr) = attr_to_restricted_expr(v)? {
            map.insert(k.clone(), expr);
        }
    }

    let ctx = Context::from_pairs(map)
        .map_err(|err| AuthzError::Schema(format!("invalid Cedar context: {err}")))?;
    match schema_action {
        Some((schema, action_uid)) => {
            let json_val = ctx
                .to_json_value()
                .map_err(|err| AuthzError::Schema(format!("serialize Cedar context failed: {err}")))?;
            Context::from_json_value(json_val, Some((schema, action_uid)))
                .map_err(|err| AuthzError::Schema(format!("Cedar context schema validation failed: {err}")))
        }
        None => Ok(ctx),
    }
}
