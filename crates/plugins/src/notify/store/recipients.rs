//! 将种类为 `user`、id 为裸 subject 的无 guard 前缀收件人记录规整为 `Recipient::user_of(guard, subject)`。
//! 规整后的记录种类变为 `identity`，重跑只处理剩余种类为 `user` 的记录。

use super::sql::{begin, failed, int, statement, text};
use super::{DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE};
use crate::notify::notification::BARE_USER;
use crate::notify::{NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, Value};
use kxed_core::GuardName;

const CHUNK: u64 = 500;

/// 一次规整的结果。`updated` 是三张表合计改写的行数；`more` 表示因单次上界停下、仍有待处理的 `user` 记录，相同参数再次调用即续接；`interrupted` 是中途的存储错误，此前各批已经提交，`updated` 仍然有效。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecipientUpdate {
    pub updated: u64,
    pub more: bool,
    pub interrupted: Option<NotifyError>,
}

pub(crate) async fn update(
    db: &DatabaseConnection,
    guard: &GuardName,
    max_rows: u64,
) -> RecipientUpdate {
    let mut done = RecipientUpdate::default();
    if let Err(error) = update_until(db, guard, max_rows, &mut done).await {
        done.interrupted = Some(error);
    }
    done
}

async fn update_until(
    db: &DatabaseConnection,
    guard: &GuardName,
    max_rows: u64,
    done: &mut RecipientUpdate,
) -> Result<(), NotifyError> {
    // 站内信表的主键是文本，outbox 与死信是整数：按列类型读回主键，原样作为 UPDATE 的条件。
    for (table, text_id) in [
        (NOTIFICATIONS_TABLE, true),
        (OUTBOX_TABLE, false),
        (DEAD_LETTER_TABLE, false),
    ] {
        loop {
            if done.updated >= max_rows {
                done.more = !bare_user_rows(db, table, text_id, 1).await?.is_empty();
                if done.more {
                    return Ok(());
                }
                break;
            }
            let wanted = CHUNK.min(max_rows - done.updated);
            let rows = bare_user_rows(db, table, text_id, wanted).await?;
            done.updated += rewrite(db, table, guard, &rows).await?;
            if (rows.len() as u64) < wanted {
                break;
            }
        }
    }
    Ok(())
}

async fn bare_user_rows<C: ConnectionTrait>(
    db: &C,
    table: &str,
    text_id: bool,
    limit: u64,
) -> Result<Vec<(Value, String)>, NotifyError> {
    let sql = bare_user_select(table, text_id);
    let values = vec![
        Value::from(BARE_USER),
        Value::from(i64::try_from(limit).unwrap_or(i64::MAX)),
    ];
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify recipient read"))?;
    rows.iter().map(|row| decode(row, text_id)).collect()
}

/// 站内信按 inbox 索引 (recipient_kind, recipient_id, id) 的顺序取，在 LIMIT 处停下，不必每批对剩余 `user` 记录排序；outbox 与死信没有以种类开头的索引，按主键顺序扫描。
fn bare_user_select(table: &str, text_id: bool) -> String {
    let order = if text_id {
        "recipient_kind, recipient_id, id"
    } else {
        "id"
    };
    format!(
        "SELECT id, recipient_id FROM {table} WHERE recipient_kind = ? ORDER BY {order} LIMIT ?"
    )
}

fn decode(row: &QueryResult, text_id: bool) -> Result<(Value, String), NotifyError> {
    let id = if text_id {
        Value::from(text(row, 0)?)
    } else {
        Value::from(int(row, 0)?)
    };
    Ok((id, text(row, 1)?))
}

/// 一批在一个事务里改写；条件带上种类 `user`，与另一次并发改写重叠时同一行只改一次。
async fn rewrite(
    db: &DatabaseConnection,
    table: &str,
    guard: &GuardName,
    rows: &[(Value, String)],
) -> Result<u64, NotifyError> {
    if rows.is_empty() {
        return Ok(0);
    }
    let sql = format!(
        "UPDATE {table} SET recipient_kind = ?, recipient_id = ? WHERE id = ? AND recipient_kind = ?"
    );
    let transaction = begin(db).await?;
    let mut updated = 0;
    for (id, subject) in rows {
        let to = Recipient::user_of(guard, subject);
        let values = vec![
            to.kind().into(),
            to.id().into(),
            id.clone(),
            BARE_USER.into(),
        ];
        let result = transaction
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await
            .map_err(failed("notify recipient update"))?;
        updated += result.rows_affected();
    }
    transaction
        .commit()
        .await
        .map_err(failed("notify recipient update"))?;
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::bare_user_select;
    use crate::notify::store::schema::create_statements;
    use crate::notify::store::{DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE};
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database};
    use crate::seaorm::SqlDialect;

    /// 每批读取待规整记录时沿索引顺序在 LIMIT 处停下：查询计划里没有为 ORDER BY 建的临时 B 树，站内信走 inbox 索引。
    #[tokio::test]
    async fn bare_user_batches_follow_an_index_instead_of_sorting_remaining_rows() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).min_connections(1);
        let db = Database::connect(options).await.unwrap();
        for statement in create_statements(SqlDialect::Sqlite) {
            db.execute_unprepared(&statement).await.unwrap();
        }
        for (table, text_id) in [
            (NOTIFICATIONS_TABLE, true),
            (OUTBOX_TABLE, false),
            (DEAD_LETTER_TABLE, false),
        ] {
            let sql = bare_user_select(table, text_id)
                .replacen('?', "'user'", 1)
                .replacen('?', "500", 1);
            let rows = db
                .query_all_raw(crate::seaorm::sea_orm::Statement::from_string(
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
                "{table}: {plan:?}"
            );
            if text_id {
                assert!(
                    plan.iter()
                        .any(|step| step.contains("kxed_notifications_inbox")),
                    "{plan:?}"
                );
            }
        }
    }
}
