use super::blocking::{compute_safe_min_id_when_idle, populate_blocking_ids};
use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::effective_ordering_key;
use crate::domain_events::store::sql_query::{OUTBOX_SELECT_COLS, decode_outbox_row};
use crate::domain_events::types::OutboxRecord;
use crate::outbox::sql::{DueScanWindow, SqlLeaseTable};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};
use std::collections::{HashMap, HashSet};

const MAX_EXCLUSION_ROUNDS: usize = 16;
const MAX_EXCLUDED_KEYS: usize = 256;

pub(super) struct RawCandidate {
    pub(super) id: i64,
    pub(super) partition_key: String,
    pub(super) entity_key: Option<String>,
    pub(super) effective_key: String,
}

struct CandidateSelection {
    candidates: Vec<(i64, String)>,
    drained: bool,
}

pub(super) fn outbox_lease_table(
    outbox_table: &str,
    next_attempt_from: Option<i64>,
) -> SqlLeaseTable<'_> {
    SqlLeaseTable {
        table: outbox_table,
        lease_until_col: "lease_until_ms",
        lease_until_nullable: false,
        next_attempt_col: Some("next_attempt_at_ms"),
        next_attempt_from,
        pending_status: Some("pending"),
        extra_due_predicate: Some("attempts < max_attempts"),
        increment_attempts_on_claim: true,
        order_by: "id",
    }
}

pub(super) async fn claim_outbox_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    due_scan: &DueScanWindow,
    owner: &str,
    now_ms: i64,
    lease_until_ms: i64,
    limit: u32,
) -> Result<Vec<OutboxRecord>, DomainEventError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let backend = db.get_database_backend();
    let from_ms = due_scan.lower_bound(now_ms);
    let min_id_bound = due_scan.min_id_bound(now_ms);
    let due_from = from_ms.map_or("", |_| " AND next_attempt_at_ms >= ?");
    let dead_letter_sql = format!(
        "UPDATE {outbox_table} \
         SET status = ?, lease_owner = NULL, lease_until_ms = 0, \
             last_error = COALESCE(last_error, ?) \
         WHERE status = ? AND lease_until_ms <= ? AND attempts >= max_attempts{due_from}"
    );
    let mut dead_letter_vals = vec![
        Value::from("dead_letter"),
        Value::from("max delivery attempts exhausted after lease expiry"),
        Value::from("pending"),
        Value::from(now_ms),
    ];
    dead_letter_vals.extend(from_ms.map(Value::from));
    db.execute_raw(statement(backend, &dead_letter_sql, dead_letter_vals))
        .await
        .map_err(|err| DomainEventError::store("claim_outbox", err))?;

    let selection =
        select_ordered_candidates(db, outbox_table, from_ms, min_id_bound, now_ms, limit)
            .await
            .map_err(|err| DomainEventError::store("claim_outbox", err))?;
    let candidates = selection.candidates;
    let ids: Vec<Value> = candidates.iter().map(|(id, _)| Value::from(*id)).collect();
    let lease = outbox_lease_table(outbox_table, from_ms);
    let rows = lease
        .claim_selected_ids(db, OUTBOX_SELECT_COLS, owner, now_ms, lease_until_ms, ids)
        .await
        .map_err(|err| DomainEventError::store("claim_outbox", err))?;
    let mut claimed: Vec<OutboxRecord> = rows
        .iter()
        .map(decode_outbox_row)
        .collect::<Result<_, _>>()?;

    // 并发争抢兜底：若某顺序键较早候选被其他实例抢走，立即退还该键后续已领行，避免跨实例乱序。
    if claimed.len() < candidates.len() {
        let surrender_ids = trailing_ids_after_missed_head(&candidates, &claimed);
        if !surrender_ids.is_empty() {
            release_claimed_leases_sql(db, outbox_table, owner, &surrender_ids)
                .await
                .map_err(|err| DomainEventError::store("claim_outbox", err))?;
            let drop_set: HashSet<i64> = surrender_ids.into_iter().collect();
            claimed.retain(|row| !drop_set.contains(&row.id));
        }
    }

    if selection.drained {
        let new_min_id = if from_ms.is_none() && claimed.is_empty() {
            compute_safe_min_id_when_idle(db, outbox_table)
                .await
                .map_err(|err| DomainEventError::store("claim_outbox", err))?
        } else {
            None
        };
        due_scan.drained_with_min_id(
            from_ms,
            now_ms,
            lease_until_ms.saturating_sub(now_ms),
            new_min_id,
        );
    }
    Ok(claimed)
}

async fn select_ordered_candidates(
    db: &DatabaseConnection,
    outbox_table: &str,
    from_ms: Option<i64>,
    min_id_bound: Option<i64>,
    now_ms: i64,
    limit: u32,
) -> Result<CandidateSelection, DbErr> {
    let target = limit as usize;
    let mut accepted: Vec<(i64, String)> = Vec::with_capacity(target.min(256));
    let mut blocked_pks: Vec<String> = Vec::new();
    let mut blocked_pk_set: HashSet<String> = HashSet::new();
    let mut blocked_empty_eks: Vec<String> = Vec::new();
    let mut blocked_empty_ek_set: HashSet<String> = HashSet::new();
    let mut min_blocking_by_key: HashMap<String, i64> = HashMap::new();
    let mut cursor_id: Option<i64> = None;
    let mut any_blocked = false;
    let mut exhausted = false;

    for _ in 0..MAX_EXCLUSION_ROUNDS {
        let remaining = target.saturating_sub(accepted.len());
        if remaining == 0 {
            break;
        }
        let page = fetch_due_page(
            db,
            outbox_table,
            from_ms,
            now_ms,
            cursor_id,
            &blocked_pks,
            &blocked_empty_eks,
            remaining as u32,
        )
        .await?;
        let fetched = page.len();
        if fetched == 0 {
            exhausted = true;
            break;
        }
        let batch_max_id = page.last().map_or(i64::MIN, |row| row.id);
        cursor_id = Some(batch_max_id);

        populate_blocking_ids(
            db,
            outbox_table,
            from_ms,
            min_id_bound,
            now_ms,
            batch_max_id,
            &page,
            &mut min_blocking_by_key,
        )
        .await?;

        for row in page {
            let is_blocked = min_blocking_by_key
                .get(&row.effective_key)
                .is_some_and(|&block_id| block_id < row.id);
            if is_blocked {
                any_blocked = true;
                if !row.partition_key.trim().is_empty() {
                    if blocked_pks.len() < MAX_EXCLUDED_KEYS
                        && blocked_pk_set.insert(row.partition_key.clone())
                    {
                        blocked_pks.push(row.partition_key);
                    }
                } else if let Some(ek) = row.entity_key.filter(|k| !k.trim().is_empty())
                    && blocked_empty_eks.len() < MAX_EXCLUDED_KEYS
                    && blocked_empty_ek_set.insert(ek.clone())
                {
                    blocked_empty_eks.push(ek);
                }
            } else {
                accepted.push((row.id, row.effective_key));
            }
        }

        if fetched < remaining {
            exhausted = true;
            break;
        }
        if blocked_pks.len() + blocked_empty_eks.len() >= MAX_EXCLUDED_KEYS {
            break;
        }
    }

    Ok(CandidateSelection {
        candidates: accepted,
        drained: exhausted && !any_blocked,
    })
}

#[allow(clippy::too_many_arguments)]
async fn fetch_due_page(
    db: &DatabaseConnection,
    outbox_table: &str,
    from_ms: Option<i64>,
    now_ms: i64,
    cursor_id: Option<i64>,
    blocked_pks: &[String],
    blocked_empty_eks: &[String],
    limit: u32,
) -> Result<Vec<RawCandidate>, DbErr> {
    let mut sql = format!(
        "SELECT id, partition_key, entity_key, event_id FROM {outbox_table} \
         WHERE status = 'pending'"
    );
    let mut vals = Vec::with_capacity(6 + blocked_pks.len() + blocked_empty_eks.len());
    if let Some(from) = from_ms {
        sql.push_str(" AND next_attempt_at_ms >= ?");
        vals.push(Value::from(from));
    }
    sql.push_str(
        " AND next_attempt_at_ms <= ? AND lease_until_ms <= ? AND attempts < max_attempts",
    );
    vals.push(Value::from(now_ms));
    vals.push(Value::from(now_ms));
    if let Some(after_id) = cursor_id {
        sql.push_str(" AND id > ?");
        vals.push(Value::from(after_id));
    }
    if !blocked_pks.is_empty() {
        sql.push_str(" AND partition_key NOT IN (");
        sql.push_str(&placeholders(blocked_pks.len()));
        sql.push(')');
        vals.extend(blocked_pks.iter().cloned().map(Value::from));
    }
    if !blocked_empty_eks.is_empty() {
        sql.push_str(" AND NOT (partition_key = '' AND entity_key IN (");
        sql.push_str(&placeholders(blocked_empty_eks.len()));
        sql.push_str("))");
        vals.extend(blocked_empty_eks.iter().cloned().map(Value::from));
    }
    sql.push_str(" ORDER BY id + 0 LIMIT ?");
    vals.push(Value::from(i64::from(limit)));

    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, vals))
        .await?;
    rows.iter()
        .map(|row| {
            let id = row.try_get_by_index::<i64>(0)?;
            let partition_key = row.try_get_by_index::<String>(1)?;
            let entity_key = row.try_get_by_index::<Option<String>>(2)?;
            let event_id = row.try_get_by_index::<String>(3)?;
            let effective_key =
                effective_ordering_key(&partition_key, entity_key.as_deref(), &event_id).to_owned();
            Ok(RawCandidate {
                id,
                partition_key,
                entity_key,
                effective_key,
            })
        })
        .collect()
}

fn trailing_ids_after_missed_head(
    candidates: &[(i64, String)],
    claimed: &[OutboxRecord],
) -> Vec<i64> {
    let claimed_ids: HashSet<i64> = claimed.iter().map(|r| r.id).collect();
    let mut gapped_keys: HashSet<&str> = HashSet::new();
    let mut surrender = Vec::new();
    for (id, key) in candidates {
        if claimed_ids.contains(id) {
            if gapped_keys.contains(key.as_str()) {
                surrender.push(*id);
            }
        } else {
            gapped_keys.insert(key.as_str());
        }
    }
    surrender
}

pub(super) async fn release_claimed_leases_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    owner: &str,
    ids: &[i64],
) -> Result<u64, DbErr> {
    if ids.is_empty() {
        return Ok(0);
    }
    let sql = format!(
        "UPDATE {outbox_table} \
         SET lease_owner = NULL, lease_until_ms = 0, \
             attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END \
         WHERE status = 'pending' AND lease_owner = ? AND id IN ({})",
        placeholders(ids.len())
    );
    let mut vals = Vec::with_capacity(1 + ids.len());
    vals.push(Value::from(owner));
    vals.extend(ids.iter().copied().map(Value::from));
    let res = db
        .execute_raw(statement(db.get_database_backend(), &sql, vals))
        .await?;
    Ok(res.rows_affected())
}

pub(super) async fn surrender_leases_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    owner: &str,
) -> Result<u64, DbErr> {
    let owners = [owner.to_owned()];
    outbox_lease_table(outbox_table, None)
        .surrender_leases(db, &owners, Value::from(0_i64), true)
        .await
}
