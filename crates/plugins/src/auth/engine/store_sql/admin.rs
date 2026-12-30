use super::SqlEntityStore;
use super::tx::build_entity_change_event;
use crate::auth::engine::store::{StoredEdge, StoredEntity, now_utc_us};
use kxed_core::audit::{Actor, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, Statement, TransactionTrait, Value as SeaValue};
use std::collections::{BTreeMap, HashMap, HashSet};

const EDGE_IN_QUERY_CHUNK_SIZE: usize = 200;

impl SqlEntityStore {
    pub(super) async fn list_edges_by_children_impl(
        &self,
        children: &[EntityUid],
        now_us: i64,
    ) -> Result<HashMap<EntityUid, Vec<StoredEdge>>, AuthzError> {
        if children.is_empty() {
            return Ok(HashMap::new());
        }
        let mut out: HashMap<EntityUid, Vec<StoredEdge>> = HashMap::with_capacity(children.len());
        let mut seen: HashSet<&EntityUid> = HashSet::with_capacity(children.len());
        let mut by_type: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for child in children {
            if seen.insert(child) {
                out.insert(child.clone(), Vec::new());
                by_type
                    .entry(child.entity_type())
                    .or_default()
                    .push(child.id());
            }
        }

        let backend = self.db.get_database_backend();
        let edges_table = &self.tables.edges;
        for (child_type, ids) in by_type {
            for chunk in ids.chunks(EDGE_IN_QUERY_CHUNK_SIZE) {
                let p_type = Self::placeholder(backend, 1);
                let mut values: Vec<SeaValue> = Vec::with_capacity(chunk.len() + 2);
                values.push(SeaValue::from(child_type.to_owned()));
                let mut in_placeholders = Vec::with_capacity(chunk.len());
                for (idx, id) in chunk.iter().enumerate() {
                    in_placeholders.push(Self::placeholder(backend, idx + 2));
                    values.push(SeaValue::from((*id).to_owned()));
                }
                let p_now = Self::placeholder(backend, chunk.len() + 2);
                values.push(SeaValue::from(now_us));
                let sql = format!(
                    "SELECT child_type, child_id, parent_type, parent_id, expires_at_us, granted_by_type, granted_by_id, reason \
                     FROM {edges_table} \
                     WHERE child_type = {p_type} AND child_id IN ({}) AND deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {p_now}) \
                     ORDER BY child_type ASC, child_id ASC, parent_type ASC, parent_id ASC",
                    in_placeholders.join(", "),
                );
                let rows = self
                    .db
                    .query_all_raw(Statement::from_sql_and_values(backend, sql, values))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "batch list edges by children failed: {err}"
                        ))
                    })?;
                for row in &rows {
                    let edge = Self::parse_edge_row(row)?;
                    out.entry(edge.child.clone()).or_default().push(edge);
                }
            }
        }
        Ok(out)
    }

    pub(super) async fn list_entity_created_at_by_type_impl(
        &self,
        entity_type: &str,
    ) -> Result<HashMap<String, i64>, AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let p1 = Self::placeholder(backend, 1);
        let sql = format!(
            "SELECT entity_id, created_at FROM {entities} \
             WHERE entity_type = {p1} AND deleted_at IS NULL"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![SeaValue::from(entity_type.to_owned())],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("list entity created_at failed: {err}"))
            })?;
        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            if let Ok(entity_id) = row.try_get::<String>("", "entity_id") {
                let created_at: i64 = row.try_get("", "created_at").unwrap_or(0);
                out.insert(entity_id, created_at);
            }
        }
        Ok(out)
    }

    pub(super) async fn paginate_entity_ids_by_created_at_impl(
        &self,
        entity_type: &str,
        descending: bool,
        limit: u64,
        offset: u64,
    ) -> Result<(Vec<String>, u64), AuthzError> {
        let backend = self.db.get_database_backend();
        let entities = &self.tables.entities;
        let p_type = Self::placeholder(backend, 1);
        let count_sql = format!(
            "SELECT COUNT(*) AS cnt FROM {entities} \
             WHERE entity_type = {p_type} AND deleted_at IS NULL"
        );
        let count_row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                count_sql,
                vec![SeaValue::from(entity_type.to_owned())],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("count entities failed: {err}")))?;
        let total = count_row
            .and_then(|r| r.try_get::<i64>("", "cnt").ok())
            .unwrap_or(0)
            .max(0) as u64;
        if total == 0 || limit == 0 {
            return Ok((Vec::new(), total));
        }
        let dir = if descending { "DESC" } else { "ASC" };
        let p_limit = Self::placeholder(backend, 2);
        let p_offset = Self::placeholder(backend, 3);
        let page_sql = format!(
            "SELECT entity_id FROM {entities} \
             WHERE entity_type = {p_type} AND deleted_at IS NULL \
             ORDER BY created_at {dir}, entity_id {dir} \
             LIMIT {p_limit} OFFSET {p_offset}"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                page_sql,
                vec![
                    SeaValue::from(entity_type.to_owned()),
                    SeaValue::from(limit.min(i64::MAX as u64) as i64),
                    SeaValue::from(offset.min(i64::MAX as u64) as i64),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("paginate entities failed: {err}")))?;
        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            if let Ok(entity_id) = row.try_get::<String>("", "entity_id") {
                ids.push(entity_id);
            }
        }
        Ok((ids, total))
    }

    pub(super) async fn create_entity_unique_impl(
        &self,
        entity: StoredEntity,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin create_entity_unique tx failed: {err}"))
        })?;
        // 先取号再查重：SQLite 的先读后写事务升级写锁时直接 BUSY，不排队。
        let rev = self.next_revision_on(&tx, backend).await?;
        let entities = &self.tables.entities;
        // 事务内先做大小写不敏感查重（含软删除行），使区分大小写的排序规则（如 TiDB utf8mb4_bin / SQLite）下也能查出重复。
        let check_sql = format!(
            "SELECT 1 AS hit FROM {entities} WHERE entity_type = {} AND LOWER(entity_id) = LOWER({}) LIMIT 1",
            Self::placeholder(backend, 1),
            Self::placeholder(backend, 2),
        );
        let existing = tx
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                check_sql,
                vec![
                    SeaValue::from(entity.uid.entity_type().to_owned()),
                    SeaValue::from(entity.uid.id().to_owned()),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("check existing entity failed: {err}"))
            })?;
        if existing.is_some() {
            return Err(AuthzError::EntityAlreadyExists(format!(
                "entity `{}` already exists",
                entity.uid
            )));
        }

        self.insert_entity_row_on(&tx, &entity, rev, now, actor, true)
            .await?;

        let change_event =
            build_entity_change_event(AuthzChangeKind::EntityCreated, &entity, actor, reason);
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit create_entity_unique tx failed: {err}"))
        })?;

        if self.audit_tables.is_none()
            && let Some(event) = change_event
        {
            self.audit.record_change(event);
        }
        Ok(())
    }

    pub(super) async fn upsert_entities_atomic_impl(
        &self,
        entities: Vec<StoredEntity>,
        actor: &Actor,
        reason: &str,
    ) -> Result<(), AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        if entities.is_empty() {
            return Ok(());
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin upsert_entities_atomic tx failed: {err}"))
        })?;
        let rev = self.next_revision_on(&tx, backend).await?;
        let mut events = Vec::with_capacity(entities.len());
        for entity in &entities {
            let _existed = self
                .upsert_entity_row_on(&tx, backend, entity, rev, now, actor)
                .await?;
            if let Some(event) =
                build_entity_change_event(AuthzChangeKind::EntityUpdated, entity, actor, reason)
            {
                self.record_change_on_conn(&tx, &event).await?;
                events.push(event);
            }
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit upsert_entities_atomic tx failed: {err}"))
        })?;

        if self.audit_tables.is_none() {
            for event in events {
                self.audit.record_change(event);
            }
        }
        Ok(())
    }
}
