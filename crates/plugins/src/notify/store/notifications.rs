//! 站内信表的读写。每条语句都带收件人条件：别人的通知读不到、标不了已读、删不掉。

use super::sql::{count, failed, int, optional_int, statement, text};
use super::NOTIFICATIONS_TABLE;
use crate::notify::{DatabaseNotification, NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use jiff::Timestamp;

const OWNED: &str = "recipient_kind = ? AND recipient_id = ?";

fn owner(of: &Recipient) -> Vec<Value> {
    vec![of.kind().to_owned().into(), of.id().to_owned().into()]
}

pub(crate) async fn insert<C: ConnectionTrait>(
    db: &C,
    id: &str,
    to: &Recipient,
    name: &str,
    body: &str,
    created_at: i64,
) -> Result<(), NotifyError> {
    let sql = format!(
        "INSERT INTO {NOTIFICATIONS_TABLE} (id, recipient_kind, recipient_id, name, body, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)"
    );
    let mut values = vec![Value::from(id)];
    values.extend(owner(to));
    values.extend([name.into(), body.into(), created_at.into()]);
    db.execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notification write"))?;
    Ok(())
}

/// 新的在前。id 是按时间有序的 19 位补零 64 位 SnowflakeId，所以游标就是上一页最后一条的 id。
pub(crate) async fn page<C: ConnectionTrait>(
    db: &C,
    of: &Recipient,
    unread_only: bool,
    before: Option<&str>,
    limit: u64,
) -> Result<Vec<DatabaseNotification>, NotifyError> {
    let mut sql = format!(
        "SELECT id, name, body, read_at, created_at FROM {NOTIFICATIONS_TABLE} WHERE {OWNED}"
    );
    let mut values = owner(of);
    if unread_only {
        sql.push_str(" AND read_at IS NULL");
    }
    if let Some(before) = before {
        sql.push_str(" AND id < ?");
        values.push(before.into());
    }
    sql.push_str(" ORDER BY id DESC LIMIT ?");
    values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notification read"))?;
    rows.iter()
        .map(|row| {
            let body = serde_json::from_str(&text(row, 2)?)
                .map_err(|_| NotifyError::Storage("stored notification body is not JSON".into()))?;
            Ok(DatabaseNotification {
                id: text(row, 0)?,
                name: text(row, 1)?,
                body,
                read_at: optional_int(row, 3)?.map(timestamp),
                created_at: timestamp(int(row, 4)?),
            })
        })
        .collect()
}

fn timestamp(millis: i64) -> Timestamp {
    Timestamp::from_millisecond(millis).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub(crate) async fn unread_count<C: ConnectionTrait>(
    db: &C,
    of: &Recipient,
) -> Result<u64, NotifyError> {
    let sql =
        format!("SELECT COUNT(*) FROM {NOTIFICATIONS_TABLE} WHERE {OWNED} AND read_at IS NULL");
    let row = db
        .query_one_raw(statement(db.get_database_backend(), &sql, owner(of)))
        .await
        .map_err(failed("notification count"))?;
    count(row)
}

/// `id` 为空时标记该收件人的全部未读。已标记为已读的行跳过更新，`read_at` 保持首次读取时间。
pub(crate) async fn mark_read<C: ConnectionTrait>(
    db: &C,
    of: &Recipient,
    id: Option<&str>,
    now: i64,
) -> Result<u64, NotifyError> {
    let mut sql =
        format!("UPDATE {NOTIFICATIONS_TABLE} SET read_at = ? WHERE {OWNED} AND read_at IS NULL");
    let mut values = vec![Value::from(now)];
    values.extend(owner(of));
    if let Some(id) = id {
        sql.push_str(" AND id = ?");
        values.push(id.into());
    }
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notification update"))?;
    Ok(result.rows_affected())
}

pub(crate) async fn delete<C: ConnectionTrait>(
    db: &C,
    of: &Recipient,
    id: &str,
) -> Result<u64, NotifyError> {
    let sql = format!("DELETE FROM {NOTIFICATIONS_TABLE} WHERE {OWNED} AND id = ?");
    let mut values = owner(of);
    values.push(id.into());
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notification delete"))?;
    Ok(result.rows_affected())
}
