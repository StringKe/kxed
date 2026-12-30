use super::SqlEntityStore;
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::store::{EntityStatus, StoredEntity, now_utc_us};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AttrValue, AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value as SeaValue};
use std::collections::BTreeMap;

pub(super) struct EncodedEntityFields {
    pub attrs_json: String,
    pub metadata_json: String,
    pub status_str: &'static str,
    pub rep_ty: Option<String>,
    pub rep_id: Option<String>,
}

pub(super) fn encode_entity_fields(
    entity: &StoredEntity,
) -> Result<EncodedEntityFields, AuthzError> {
    let attrs_json = serde_json::to_string(&entity.attrs)
        .map_err(|err| AuthzError::Internal(format!("serialize entity attrs: {err}")))?;
    let metadata_json = if entity.metadata_json.trim().is_empty() {
        "{}".to_owned()
    } else {
        entity.metadata_json.clone()
    };
    let (status_str, rep_ty, rep_id) = match &entity.status {
        EntityStatus::Active => ("active", None::<String>, None::<String>),
        EntityStatus::Deprecated { replaced_by } => (
            "deprecated",
            replaced_by.as_ref().map(|u| u.entity_type().to_owned()),
            replaced_by.as_ref().map(|u| u.id().to_owned()),
        ),
    };
    Ok(EncodedEntityFields {
        attrs_json,
        metadata_json,
        status_str,
        rep_ty,
        rep_id,
    })
}

pub(super) fn build_entity_change_event(
    kind: AuthzChangeKind,
    entity: &StoredEntity,
    actor: &Actor,
    reason: &str,
) -> Option<AuthzChangeEvent> {
    AuthzChangeEvent::new(kind, actor, entity.uid.clone(), reason)
        .ok()
        .map(|mut event| {
            if let Ok(val) = serde_json::to_value(entity) {
                event = event.with_after(val);
            }
            event
        })
}

pub(super) fn is_unique_violation(err: &sea_orm::DbErr) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("duplicate entry")
        || msg.contains("unique constraint")
        || msg.contains("duplicate key")
        || msg.contains("primary key")
        || msg.contains("1062")
        || msg.contains("23000")
        || msg.contains("23505")
}

impl SqlEntityStore {
    pub(super) async fn record_change_on_conn<C: ConnectionTrait>(
        &self,
        conn: &C,
        event: &AuthzChangeEvent,
    ) -> Result<(), AuthzError> {
        if let Some(ref tables) = self.audit_tables {
            SqlAuthzAuditSink::record_change_on_tables(conn, tables, event).await?;
        }
        Ok(())
    }

    /// 在指定连接/事务上纯插入新实体行（不做覆盖，主键或唯一冲突由调用方处理）。
    pub(super) async fn insert_entity_row_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        entity: &StoredEntity,
        rev: u64,
        now: i64,
        actor: &Actor,
        map_unique_conflict: bool,
    ) -> Result<(), AuthzError> {
        let backend = conn.get_database_backend();
        let fields = encode_entity_fields(entity)?;
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);
        let entities = &self.tables.entities;
        let placeholders: Vec<String> = (1..=14).map(|i| Self::placeholder(backend, i)).collect();
        let ins_sql = format!(
            "INSERT INTO {entities} (entity_type, entity_id, attrs_json, metadata_json, status, replaced_by_type, replaced_by_id, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
            placeholders.join(", ")
        );
        let result = conn
            .execute_raw(Statement::from_sql_and_values(
                backend,
                ins_sql,
                vec![
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                    SeaValue::from(fields.attrs_json),
                    SeaValue::from(fields.metadata_json),
                    SeaValue::from(fields.status_str.to_owned()),
                    SeaValue::from(fields.rep_ty),
                    SeaValue::from(fields.rep_id),
                    SeaValue::from(rev as i64),
                    SeaValue::from(now),
                    SeaValue::from(actor_id.clone()),
                    SeaValue::from(Some(actor_ty.clone())),
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                ],
            ))
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(err) if map_unique_conflict && is_unique_violation(&err) => Err(
                AuthzError::EntityAlreadyExists(format!("entity `{}` already exists", entity.uid)),
            ),
            Err(err) => Err(AuthzError::Unavailable(format!(
                "insert entity row failed: {err}"
            ))),
        }
    }

    /// 在指定连接/事务上幂等写入实体：未软删行原地 `UPDATE` 以保留 `created_at`/`created_by_*`，否则重建插入。
    pub(super) async fn upsert_entity_row_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
        entity: &StoredEntity,
        rev: u64,
        now: i64,
        actor: &Actor,
    ) -> Result<bool, AuthzError> {
        let entities = &self.tables.entities;
        let check_sql = format!(
            "SELECT 1 AS hit FROM {entities} WHERE entity_type = {} AND entity_id = {} AND deleted_at IS NULL",
            Self::placeholder(backend, 1),
            Self::placeholder(backend, 2),
        );
        let exists_active = conn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                check_sql,
                vec![
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("check existing entity failed: {err}")))?
            .is_some();

        if exists_active {
            let fields = encode_entity_fields(entity)?;
            let actor_ty = actor.entity_type().to_owned();
            let actor_id = actor.entity_id().map(str::to_owned);
            let upd_sql = format!(
                "UPDATE {entities} SET attrs_json = {}, metadata_json = {}, status = {}, replaced_by_type = {}, replaced_by_id = {}, revision = {}, updated_at = {}, updated_by_id = {}, updated_by_type = {} \
                 WHERE entity_type = {} AND entity_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
                Self::placeholder(backend, 7),
                Self::placeholder(backend, 8),
                Self::placeholder(backend, 9),
                Self::placeholder(backend, 10),
                Self::placeholder(backend, 11),
            );
            conn.execute_raw(Statement::from_sql_and_values(
                backend,
                upd_sql,
                vec![
                    SeaValue::from(fields.attrs_json),
                    SeaValue::from(fields.metadata_json),
                    SeaValue::from(fields.status_str.to_owned()),
                    SeaValue::from(fields.rep_ty),
                    SeaValue::from(fields.rep_id),
                    SeaValue::from(rev as i64),
                    SeaValue::from(now),
                    SeaValue::from(actor_id),
                    SeaValue::from(Some(actor_ty)),
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("upsert entity update step failed: {err}"))
            })?;
            return Ok(true);
        }

        let del_sql = format!(
            "DELETE FROM {entities} WHERE entity_type = {} AND entity_id = {}",
            Self::placeholder(backend, 1),
            Self::placeholder(backend, 2),
        );
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![
                SeaValue::from(entity.uid.entity_type().to_owned()),
                SeaValue::from(entity.uid.id().to_owned()),
            ],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("upsert entity delete step failed: {err}"))
        })?;
        self.insert_entity_row_on(conn, entity, rev, now, actor, false)
            .await?;
        Ok(false)
    }

    /// 在调用方已开启的 SQL 事务上原子写入实体与审计（提交后建议失效本地闭包缓存）；不在事务中的连接不保证版本号唯一。
    /// 版本号行锁持有到事务结束：放在末尾、改完业务行之后调用（[`Self::set_entity_active_on_tx`] 同样），否则可能互相等锁；
    /// 持有该事务时不要经另一条连接调用本存储的写方法，那样会自己等自己直到锁超时。
    pub async fn upsert_entity_on_tx<C: ConnectionTrait>(
        &self,
        tx: &C,
        entity: StoredEntity,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let backend = tx.get_database_backend();
        let now = now_utc_us();
        let rev = self.next_revision_on(tx, backend).await?;
        let _existed = self
            .upsert_entity_row_on(tx, backend, &entity, rev, now, actor)
            .await?;
        if let Some(ref event) =
            build_entity_change_event(AuthzChangeKind::EntityUpdated, &entity, actor, reason)
        {
            self.record_change_on_conn(tx, event).await?;
        }
        crate::auth::engine::closure_cache::invalidate();
        Ok(())
    }

    /// 在调用方已开启的 SQL 事务或连接上原子切换已有未删实体的 `active` 属性；实体不存在或状态未变返回 `Ok(false)`。
    pub async fn set_entity_active_on_tx<C: ConnectionTrait>(
        &self,
        tx: &C,
        uid: &EntityUid,
        active: bool,
        actor: &Actor,
        reason: &str,
    ) -> Result<bool, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let backend = tx.get_database_backend();
        let entities = &self.tables.entities;
        let sel_sql = format!(
            "SELECT attrs_json, metadata_json, status, replaced_by_type, replaced_by_id \
             FROM {entities} WHERE entity_type = {} AND entity_id = {} AND deleted_at IS NULL",
            Self::placeholder(backend, 1),
            Self::placeholder(backend, 2),
        );
        let Some(row) = tx
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sel_sql,
                vec![
                    SeaValue::from(uid.entity_type().to_owned()),
                    SeaValue::from(uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("tx load entity failed: {err}")))?
        else {
            return Ok(false);
        };

        let attrs_raw: String = row
            .try_get("", "attrs_json")
            .map_err(|e| AuthzError::Internal(format!("invalid attrs_json column: {e}")))?;
        let mut attrs: BTreeMap<String, AttrValue> = serde_json::from_str(&attrs_raw)
            .map_err(|e| AuthzError::Internal(format!("parse attrs_json failed: {e}")))?;
        if matches!(attrs.get("active"), Some(AttrValue::Bool(cur)) if *cur == active) {
            return Ok(false);
        }
        attrs.insert("active".to_owned(), AttrValue::Bool(active));

        let metadata_json: String = row
            .try_get("", "metadata_json")
            .unwrap_or_else(|_| "{}".to_owned());
        let status_str: String = row
            .try_get("", "status")
            .unwrap_or_else(|_| "active".to_owned());
        let rep_ty: Option<String> = row.try_get("", "replaced_by_type").ok().flatten();
        let rep_id: Option<String> = row.try_get("", "replaced_by_id").ok().flatten();
        let status = if status_str == "deprecated" {
            let replaced_by = match (rep_ty, rep_id) {
                (Some(t), Some(i)) => EntityUid::new(t, i).ok(),
                _ => None,
            };
            EntityStatus::Deprecated { replaced_by }
        } else {
            EntityStatus::Active
        };

        let mut entity = StoredEntity::new(uid.clone());
        entity.attrs = attrs;
        entity.metadata_json = metadata_json;
        entity.status = status;

        self.upsert_entity_on_tx(tx, entity, actor, reason).await?;
        Ok(true)
    }
}
