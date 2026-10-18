//! 把连接 uid 带 guard 之前写下的用户收件人（种类 `user`、id 是裸 subject）改写成 `Recipient::user_of(guard, subject)`。
//! 改写后的行种类不再是 `user`，所以重跑只处理剩下的旧行；滚动发布期间旧进程新写的行在结束后再跑一次即可。

use super::sql::{begin, failed, int, statement, text};
use super::{DEAD_LETTER_TABLE, NOTIFICATIONS_TABLE, OUTBOX_TABLE};
use crate::notification::LEGACY_USER;
use crate::{NotifyError, Recipient};
use kxed_core::GuardName;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, Value};

const CHUNK: u64 = 500;

/// 一次改写的结果。`updated` 是三张表合计改写的行数；`more` 表示因单次上界停下、还有旧行，同样的参数再调用一次即续接；
/// `interrupted` 是中途的存储错误，此前各批已经提交，`updated` 仍然有效。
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
                done.more = !legacy_rows(db, table, text_id, 1).await?.is_empty();
                if done.more {
                    return Ok(());
                }
                break;
            }
            let wanted = CHUNK.min(max_rows - done.updated);
            let rows = legacy_rows(db, table, text_id, wanted).await?;
            done.updated += rewrite(db, table, guard, &rows).await?;
            if (rows.len() as u64) < wanted {
                break;
            }
        }
    }
    Ok(())
}

async fn legacy_rows<C: ConnectionTrait>(
    db: &C,
    table: &str,
    text_id: bool,
    limit: u64,
) -> Result<Vec<(Value, String)>, NotifyError> {
    let sql = format!(
        "SELECT id, recipient_id FROM {table} WHERE recipient_kind = ? ORDER BY id LIMIT ?"
    );
    let values = vec![
        Value::from(LEGACY_USER),
        Value::from(i64::try_from(limit).unwrap_or(i64::MAX)),
    ];
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify recipient read"))?;
    rows.iter().map(|row| decode(row, text_id)).collect()
}

fn decode(row: &QueryResult, text_id: bool) -> Result<(Value, String), NotifyError> {
    let id = if text_id {
        Value::from(text(row, 0)?)
    } else {
        Value::from(int(row, 0)?)
    };
    Ok((id, text(row, 1)?))
}

/// 一批在一个事务里改写；条件带上旧种类，与另一次并发的改写重叠时同一行只改一次。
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
            LEGACY_USER.into(),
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
