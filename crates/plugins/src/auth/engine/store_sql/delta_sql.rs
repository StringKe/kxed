use super::SqlEntityStore;
use kxed_core::auth::EntityUid;
use sea_orm::{DbBackend, Value as SeaValue};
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
