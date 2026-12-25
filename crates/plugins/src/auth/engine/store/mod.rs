//! 统一 Cedar `EntityStore` 抽象与内存后端实现（单机原生开箱即用，不绑定 Mesh）。
//! 承载实体、归属边、策略、策略模板与模板链接以及独立应用清单。

#[cfg(test)]
mod bench;
mod cedar_codec;
mod defaults;
mod memory;
mod memory_admin;
mod memory_delta;
mod memory_sync;
mod memory_templates;
mod sync_state;
mod types;

pub(crate) use cedar_codec::{
    build_cedar_context, build_cedar_entities, parse_action_uid, to_cedar_uid,
};
pub(crate) use defaults::validate_template_link_mutation;
pub use memory::MemoryEntityStore;
pub(crate) use sync_state::{
    DeltaApplyAction, classify_delta_apply, generate_authority_id, is_authority_switched,
    normalize_authority_id,
};
pub use types::{
    EntityStatus, StoreDelta, StoredEdge, StoredEntity, StoredManifest, StoredPolicy,
    StoredPolicyTemplate, StoredTemplateLink,
};

use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, BoxFuture, EntityUid};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// 统一实体、策略、策略模板与清单存储契约（支持 Memory / SQL / Redis 后端）。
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

    /// 列出全部启用的 Cedar 策略模板。
    fn list_policy_templates<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<Vec<StoredPolicyTemplate>, AuthzError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 写入或更新 Cedar 策略模板并返回递增版本号 `revision`。
    fn put_policy_template<'a>(
        &'a self,
        _template: StoredPolicyTemplate,
        _actor: &'a Actor,
        _reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async {
            Err(AuthzError::Unavailable(
                "policy templates are not supported by this EntityStore".to_owned(),
            ))
        })
    }

    /// 删除 Cedar 策略模板并级联撤销引用该模板的全部链接，返回递增版本号 `revision`。
    fn delete_policy_template<'a>(
        &'a self,
        _template_id: &'a str,
        _actor: &'a Actor,
        _reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async {
            Err(AuthzError::Unavailable(
                "policy templates are not supported by this EntityStore".to_owned(),
            ))
        })
    }

    /// 列出全部未删除且未过期的 Cedar 策略模板链接。
    fn list_template_links<'a>(
        &'a self,
        _now_us: i64,
    ) -> BoxFuture<'a, Result<Vec<StoredTemplateLink>, AuthzError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 写入或更新策略模板链接（将 `?principal` / `?resource` 绑定到具体实体）并返回递增版本号。
    fn link_template<'a>(
        &'a self,
        _link: StoredTemplateLink,
        _actor: &'a Actor,
        _reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async {
            Err(AuthzError::Unavailable(
                "template links are not supported by this EntityStore".to_owned(),
            ))
        })
    }

    /// 撤销指定策略模板链接并返回递增版本号（撤单站毫秒级增量生效）。
    fn unlink_template<'a>(
        &'a self,
        _link_id: &'a str,
        _actor: &'a Actor,
        _reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async {
            Err(AuthzError::Unavailable(
                "template links are not supported by this EntityStore".to_owned(),
            ))
        })
    }

    /// 持久化应用授权清单到独立清单存储（不混入 `kxed_auth_entities` 也不进入 `StoreDelta`）。
    fn put_manifest<'a>(
        &'a self,
        _manifest: StoredManifest,
        _actor: &'a Actor,
        _reason: &'a str,
    ) -> BoxFuture<'a, Result<u64, AuthzError>> {
        Box::pin(async {
            Err(AuthzError::Unavailable(
                "manifest storage is not supported by this EntityStore".to_owned(),
            ))
        })
    }

    /// 按 `app_slug` 读取已持久化的应用授权清单。
    fn get_manifest<'a>(
        &'a self,
        _app_slug: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredManifest>, AuthzError>> {
        Box::pin(async { Ok(None) })
    }

    /// 列出全部已持久化的应用授权清单（按 `app_slug` 升序）。
    fn list_manifests<'a>(&'a self) -> BoxFuture<'a, Result<Vec<StoredManifest>, AuthzError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 当前单调递增版本号（供多实例同步对账）。
    fn current_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>>;

    /// 已完整安装的 Hub 权威同步水位（与本地投影写入水位分离）。
    fn authoritative_revision<'a>(&'a self) -> BoxFuture<'a, Result<u64, AuthzError>> {
        self.current_revision()
    }

    /// 读取或首次原子生成并持久化本存储作为权威源（Hub）时的稳定实例标识；库重建即变。
    fn authority_id<'a>(&'a self) -> BoxFuture<'a, Result<Option<String>, AuthzError>> {
        Box::pin(async { Ok(None) })
    }

    /// 读取本存储作为镜像（Spoke）已记录的 Hub 权威状态 `(authority_id, authoritative_revision)`。
    fn authoritative_state<'a>(
        &'a self,
    ) -> BoxFuture<'a, Result<(Option<String>, u64), AuthzError>> {
        Box::pin(async move { Ok((None, self.authoritative_revision().await?)) })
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

    /// 批量按子实体列表反查全部未删除且未过期的授权边（空输入返回空映射；每个去重子实体均占键）。
    fn list_edges_by_children<'a>(
        &'a self,
        children: &'a [EntityUid],
        now_us: i64,
    ) -> BoxFuture<'a, Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError>> {
        defaults::default_list_edges_by_children(self, children, now_us)
    }

    /// 按实体类型列出全部未删除实体的创建时间（UTC 微秒）；不维护创建时间的后端可返回空映射。
    fn list_entity_created_at_by_type<'a>(
        &'a self,
        _entity_type: &'a str,
    ) -> BoxFuture<'a, Result<HashMap<String, i64>, AuthzError>> {
        Box::pin(async { Ok(HashMap::new()) })
    }

    /// 按 `created_at` 与 `entity_id` 复合排序分页列出未删除实体 ID，返回 `(page_ids, total)`。
    fn paginate_entity_ids_by_created_at<'a>(
        &'a self,
        entity_type: &'a str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> BoxFuture<'a, Result<(Vec<String>, u64), AuthzError>> {
        defaults::default_paginate_entity_ids(self, entity_type, descending, limit, offset)
    }

    /// 唯一新建实体：同类型下已存在 ASCII 大小写不敏感的同 ID 记录时返回 [`AuthzError::EntityAlreadyExists`]。
    fn create_entity_unique<'a>(
        &'a self,
        entity: StoredEntity,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        defaults::default_create_entity_unique(self, entity, actor, reason)
    }

    /// 在单次本地变更批次中原子写入多个实体并记录审计（不修改 `authoritative_revision` 同步水位）。
    fn upsert_entities_atomic<'a>(
        &'a self,
        entities: Vec<StoredEntity>,
        actor: &'a Actor,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<(), AuthzError>> {
        defaults::default_upsert_entities_atomic(self, entities, actor, reason)
    }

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
