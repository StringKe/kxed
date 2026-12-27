use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::sql_query::{OUTBOX_SELECT_COLS, decode_outbox_row};
use crate::domain_events::types::OutboxRecord;
use crate::outbox::sql::{DueScanWindow, SqlLeaseTable};
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};
use std::collections::HashSet;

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

    let candidates = select_ordered_candidates(db, outbox_table, from_ms, now_ms, limit)
        .await
        .map_err(|err| DomainEventError::store("claim_outbox", err))?;
    let drained = candidates.len() < limit as usize;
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

    if drained {
        due_scan.drained(from_ms, now_ms, lease_until_ms.saturating_sub(now_ms));
    }
    Ok(claimed)
}

async fn select_ordered_candidates(
    db: &DatabaseConnection,
    outbox_table: &str,
    from_ms: Option<i64>,
    now_ms: i64,
    limit: u32,
) -> Result<Vec<(i64, String)>, DbErr> {
    let o_due_from = from_ms.map_or("", |_| " AND o.next_attempt_at_ms >= ?");
    let p_due_from = from_ms.map_or("", |_| " OR p.next_attempt_at_ms < ?");
    let sql = format!(
        "SELECT o.id, o.partition_key FROM {outbox_table} o \
         WHERE o.status = 'pending'{o_due_from} \
           AND o.next_attempt_at_ms <= ? AND o.lease_until_ms <= ? AND o.attempts < o.max_attempts \
           AND NOT EXISTS (\
               SELECT 1 FROM {outbox_table} p \
               WHERE o.partition_key <> '' \
                 AND p.status = 'pending' \
                 AND p.partition_key = o.partition_key \
                 AND p.id < o.id \
                 AND (p.lease_until_ms > ? OR p.next_attempt_at_ms > ? OR p.attempts >= p.max_attempts{p_due_from})\
           ) \
         ORDER BY o.id + 0 LIMIT ?"
    );
    let mut vals = Vec::with_capacity(7);
    if let Some(from) = from_ms {
        vals.push(Value::from(from));
    }
    vals.push(Value::from(now_ms));
    vals.push(Value::from(now_ms));
    vals.push(Value::from(now_ms));
    vals.push(Value::from(now_ms));
    if let Some(from) = from_ms {
        vals.push(Value::from(from));
    }
    vals.push(Value::from(i64::from(limit)));
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, vals))
        .await?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get_by_index::<i64>(0)?,
                row.try_get_by_index::<String>(1)?,
            ))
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
        if key.is_empty() {
            continue;
        }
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
