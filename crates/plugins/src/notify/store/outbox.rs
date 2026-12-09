use super::sql::{failed, int, int32, placeholders, statement, text};
use super::OUTBOX_TABLE;
use crate::notify::{NotifyError, Recipient};
use crate::outbox::sql::{bounded_error, SqlLeaseTable};
use crate::seaorm::sea_orm::{ConnectionTrait, QueryResult, Value};

const COLUMNS: &str = "notification_id, channel, recipient_kind, recipient_id, name, body";
const LEASE_TABLE: SqlLeaseTable = SqlLeaseTable {
    table: OUTBOX_TABLE,
    lease_until_col: "lease_until",
    lease_until_nullable: false,
    next_attempt_col: None,
    pending_status: None,
    increment_attempts_on_claim: true,
    order_by: "id",
};

/// 待投递的一行：一条通知在一个通道上的投递。`id` 是 outbox 序号，同时是通道的幂等键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delivery {
    pub id: i64,
    pub notification_id: String,
    pub channel: String,
    pub recipient: Recipient,
    pub name: String,
    pub body: String,
    /// 已含本次领取。
    pub attempts: i64,
}

/// 在调用方的连接或事务里追加一行；事务回滚时它一起消失。
pub(crate) async fn insert<C: ConnectionTrait>(
    db: &C,
    row: &Delivery,
    created_at: i64,
) -> Result<(), NotifyError> {
    let sql =
        format!("INSERT INTO {OUTBOX_TABLE} (id, {COLUMNS}, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)");
    let mut values = Vec::with_capacity(8);
    values.push(kxed_utils::id::next_id_i64().into());
    values.extend(row_values(row));
    values.push(created_at.into());
    db.execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify outbox write"))?;
    Ok(())
}

pub(crate) fn row_values(row: &Delivery) -> Vec<Value> {
    vec![
        row.notification_id.clone().into(),
        row.channel.clone().into(),
        row.recipient.kind().to_owned().into(),
        row.recipient.id().to_owned().into(),
        row.name.clone().into(),
        row.body.clone().into(),
    ]
}

/// `offset` 是 `COLUMNS` 第一列在结果行里的位置。
pub(crate) fn read_row(
    row: &QueryResult,
    id: i64,
    offset: usize,
    attempts: i64,
) -> Result<Delivery, NotifyError> {
    Ok(Delivery {
        id,
        notification_id: text(row, offset)?,
        channel: text(row, offset + 1)?,
        recipient: Recipient::stored(text(row, offset + 2)?, text(row, offset + 3)?),
        name: text(row, offset + 4)?,
        body: text(row, offset + 5)?,
        attempts,
    })
}

/// 租约领取：复用共享 `outbox::sql::SqlLeaseTable` 的跨方言三步条件 UPDATE 原子认领。
pub(crate) async fn claim<C: ConnectionTrait>(
    db: &C,
    token: &str,
    now: i64,
    lease_until: i64,
    limit: u32,
) -> Result<Vec<Delivery>, NotifyError> {
    let select_cols = format!("id, attempts, {COLUMNS}");
    let rows = LEASE_TABLE
        .claim_i64(db, &select_cols, token, now, lease_until, limit)
        .await
        .map_err(failed("notify outbox claim"))?;
    rows.iter()
        .map(|row| read_row(row, int(row, 0)?, 2, int32(row, 1)?))
        .collect()
}

/// 按 id 领取，一批里同一收件人的行按写入顺序逐条投递；按 `lease_until` 排序会让退避后的重试行排到新行后面。
#[cfg(test)]
fn candidates() -> String {
    LEASE_TABLE.candidate_sql()
}

/// 只删除仍由本令牌持有的行：租约过期后被他人接手的行交给接手者处理。
pub(crate) async fn delete<C: ConnectionTrait>(
    db: &C,
    token: &str,
    ids: &[i64],
) -> Result<u64, NotifyError> {
    LEASE_TABLE
        .delete_owned_i64(db, token, ids)
        .await
        .map_err(failed("notify outbox delete"))
}

/// 释放租约并把下次可领取时间推到 `retry_at`。`refund` 为 true 时本次领取不计入尝试次数，用于投递面整体不可用：长时间故障不应把正常通知推进死信。
pub(crate) async fn release<C: ConnectionTrait>(
    db: &C,
    token: &str,
    ids: &[i64],
    retry_at: i64,
    error: &str,
    refund: bool,
) -> Result<(), NotifyError> {
    if ids.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "UPDATE {OUTBOX_TABLE} SET lease_owner = NULL, lease_until = ?, last_error = ?, \
         attempts = attempts - ? WHERE lease_owner = ? AND id IN ({})",
        placeholders(ids.len())
    );
    let mut values = vec![
        Value::from(retry_at),
        Value::from(bounded_error(error)),
        Value::from(i32::from(refund)),
        Value::from(token),
    ];
    values.extend(ids.iter().copied().map(Value::from));
    db.execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify outbox release"))?;
    Ok(())
}

/// 交还这些令牌仍持有的全部行：立即可领，并退还本次领取计入的尝试次数。
/// `last_error` 保持原值，交还不是这些通知的失败原因。
pub(crate) async fn surrender<C: ConnectionTrait>(
    db: &C,
    tokens: &[String],
    now: i64,
) -> Result<(), NotifyError> {
    LEASE_TABLE
        .surrender_leases(db, tokens, Value::from(now), true)
        .await
        .map_err(failed("notify outbox release"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::candidates;
    use crate::notify::store::schema::create_statements;
    use crate::notify::store::OUTBOX_TABLE;
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database, Statement};
    use crate::seaorm::SqlDialect;

    /// 统计显示只有少数行到期时，领取仍沿 id 序在 LIMIT 处停下，查询计划里没有为 ORDER BY 建的临时 B 树。
    /// 没有统计时 SQLite 本来就按 rowid 扫描，所以先写入租约各不相同的行再 ANALYZE。
    #[tokio::test]
    async fn claim_candidates_follow_id_order_instead_of_sorting_due_rows() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).min_connections(1);
        let db = Database::connect(options).await.unwrap();
        for statement in create_statements(SqlDialect::Sqlite) {
            db.execute_unprepared(&statement).await.unwrap();
        }
        db.execute_unprepared(&format!(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 2000) \
             INSERT INTO {OUTBOX_TABLE} (id, notification_id, channel, recipient_kind, recipient_id, \
             name, body, created_at, lease_until) \
             SELECT x, 'n', 'push', 'user', 'u', 'paid', '{{}}', x, x FROM n"
        ))
        .await
        .unwrap();
        db.execute_unprepared("ANALYZE").await.unwrap();
        let sql = candidates().replacen('?', "5", 1).replacen('?', "100", 1);
        let rows = db
            .query_all_raw(Statement::from_string(
                db.get_database_backend(),
                format!("EXPLAIN QUERY PLAN {sql}"),
            ))
            .await
            .unwrap();
        let plan: Vec<String> = rows
            .iter()
            .map(|row| row.try_get_by_index::<String>(3).unwrap())
            .collect();
        assert!(
            plan.iter().all(|step| !step.contains("TEMP B-TREE")),
            "{plan:?}"
        );
    }
}
