use super::SqlEntityStore;
use crate::auth::engine::store::StoreDelta;
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value as SeaValue};
use std::collections::HashMap;
use std::hash::Hash;

pub(super) const DELTA_DELETE_CHUNK: usize = 100;
pub(super) const DELTA_ENTITY_CHUNK: usize = 50;
pub(super) const DELTA_EDGE_CHUNK: usize = 50;
pub(super) const DELTA_POLICY_CHUNK: usize = 80;

pub(super) fn dedup_last<'a, T, K: Eq + Hash>(
    items: &'a [T],
    key_fn: impl Fn(&'a T) -> K,
) -> Vec<&'a T> {
    let mut last_idx: HashMap<K, usize> = HashMap::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        last_idx.insert(key_fn(item), idx);
    }
    items
        .iter()
        .enumerate()
        .filter(|(idx, item)| last_idx.get(&key_fn(item)) == Some(idx))
        .map(|(_, item)| item)
        .collect()
}

pub(super) fn next_ph(backend: DbBackend, idx: &mut usize) -> String {
    let ph = SqlEntityStore::placeholder(backend, *idx);
    *idx += 1;
    ph
}

pub(super) fn row_placeholders(backend: DbBackend, cols: usize, idx: &mut usize) -> String {
    let phs: Vec<String> = (0..cols).map(|_| next_ph(backend, idx)).collect();
    format!("({})", phs.join(", "))
}

pub(super) fn soft_delete_header(
    backend: DbBackend,
    now: i64,
    rev: i64,
    idx: &mut usize,
) -> (String, Vec<SeaValue>) {
    let p1 = next_ph(backend, idx);
    let p2 = next_ph(backend, idx);
    let p3 = next_ph(backend, idx);
    let p4 = next_ph(backend, idx);
    let set_clause = format!(
        "SET deleted_at = {p1}, deleted_by_type = {p2}, updated_at = {p3}, revision = {p4}"
    );
    let vals = vec![
        SeaValue::from(now),
        SeaValue::from(Some("sync".to_owned())),
        SeaValue::from(now),
        SeaValue::from(rev),
    ];
    (set_clause, vals)
}

pub(super) fn build_uid_conds(
    backend: DbBackend,
    uids: &[&EntityUid],
    ty_col: &str,
    id_col: &str,
    idx: &mut usize,
    vals: &mut Vec<SeaValue>,
) -> String {
    let mut conds = Vec::with_capacity(uids.len());
    for uid in uids {
        let p_ty = next_ph(backend, idx);
        let p_id = next_ph(backend, idx);
        conds.push(format!("({ty_col} = {p_ty} AND {id_col} = {p_id})"));
        vals.push(SeaValue::from(uid.entity_type().to_owned()));
        vals.push(SeaValue::from(uid.id().to_owned()));
    }
    conds.join(" OR ")
}

pub(super) fn build_edge_pk_conds(
    backend: DbBackend,
    pairs: &[(&EntityUid, &EntityUid)],
    idx: &mut usize,
    vals: &mut Vec<SeaValue>,
) -> String {
    let mut conds = Vec::with_capacity(pairs.len());
    for (child, parent) in pairs {
        let p1 = next_ph(backend, idx);
        let p2 = next_ph(backend, idx);
        let p3 = next_ph(backend, idx);
        let p4 = next_ph(backend, idx);
        conds.push(format!(
            "(child_type = {p1} AND child_id = {p2} AND parent_type = {p3} AND parent_id = {p4})"
        ));
        vals.push(SeaValue::from(child.entity_type().to_owned()));
        vals.push(SeaValue::from(child.id().to_owned()));
        vals.push(SeaValue::from(parent.entity_type().to_owned()));
        vals.push(SeaValue::from(parent.id().to_owned()));
    }
    conds.join(" OR ")
}

impl SqlEntityStore {
    pub(super) async fn apply_soft_deletes<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        delta: &StoreDelta,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let entities_table = &self.tables.entities;
        let edges_table = &self.tables.edges;
        let del_uids: Vec<&EntityUid> = delta.deleted_entities.iter().collect();
        for chunk in del_uids.chunks(DELTA_DELETE_CHUNK) {
            for (table, ty_col, id_col, extra_where, label) in [
                (
                    entities_table.as_str(),
                    "entity_type",
                    "entity_id",
                    "",
                    "delete entity",
                ),
                (
                    edges_table.as_str(),
                    "child_type",
                    "child_id",
                    "deleted_at IS NULL AND ",
                    "cascade delete entity edges",
                ),
                (
                    edges_table.as_str(),
                    "parent_type",
                    "parent_id",
                    "deleted_at IS NULL AND ",
                    "cascade delete entity edges",
                ),
            ] {
                let mut idx = 1;
                let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
                let cond = build_uid_conds(backend, chunk, ty_col, id_col, &mut idx, &mut vals);
                let sql = format!("UPDATE {table} {set_clause} WHERE {extra_where}({cond})");
                tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta {label} failed: {err}"))
                    })?;
            }
        }

        let del_edges: Vec<(&EntityUid, &EntityUid)> =
            delta.deleted_edges.iter().map(|(c, p)| (c, p)).collect();
        for chunk in del_edges.chunks(DELTA_DELETE_CHUNK) {
            let mut idx = 1;
            let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
            let cond = build_edge_pk_conds(backend, chunk, &mut idx, &mut vals);
            let sql = format!("UPDATE {edges_table} {set_clause} WHERE {cond}");
            tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta delete edge failed: {err}"))
                })?;
        }
        Ok(())
    }
}
