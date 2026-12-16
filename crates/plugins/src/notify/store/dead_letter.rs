use super::outbox::{self, read_row, row_values, OutboxDelivery};
use super::sql::{begin, bounded, failed, int, int32, now_ms, placeholders, statement, text};
use super::NotifyTables;
use crate::notify::{NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_REASON_BYTES: usize = 512;
const REPLAY_CHUNK: u64 = 200;

/// 一次重放至多处理的死信数，与运维命令一次运行的行数上界相同：约束的是一次调用占用共享库的时间。
pub const MAX_REPLAY_ROWS: u64 = kxed_core::command::MAX_RUN_ROWS as u64;

/// 放弃自动重试的一次通道投递。`outbox_id` 是它在 outbox 里的序号，即当时下发给通道的幂等键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetter {
    pub id: u64,
    pub outbox_id: u64,
    pub notification_id: String,
    pub channel: String,
    pub recipient: Recipient,
    pub name: String,
    pub body: String,
    pub reason: String,
    pub attempts: u32,
    pub failed_at: SystemTime,
}

/// 把仍由本令牌持有的 outbox 行移入死信，删除与写入在同一事务里完成。租约到期后已被他人接手的行删除 0 行，去向由接手者决定，这里不为它写死信。返回写入的条数。
pub(crate) async fn move_claimed(
    db: &DatabaseConnection,
    tables: &NotifyTables,
    token: &str,
    dead: &[(OutboxDelivery, String)],
) -> Result<u64, NotifyError> {
    if dead.is_empty() {
        return Ok(0);
    }
    let dead_letter_table = &tables.dead_letter;
    let sql = format!(
        "INSERT INTO {dead_letter_table} (id, notification_id, channel, recipient_kind, recipient_id, \
         name, body, outbox_id, reason, attempts, failed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    );
    let failed_at = now_ms();
    let transaction = begin(db).await?;
    let mut moved = Vec::new();
    for (row, reason) in dead {
        if outbox::delete(&transaction, &tables.outbox, token, &[row.id]).await? == 0 {
            continue;
        }
        let mut values = Vec::with_capacity(11);
        values.push(kxed_utils::id::next_id_i64().into());
        values.extend(row_values(row));
        values.push(row.id.into());
        values.push(bounded(reason, MAX_REASON_BYTES).into());
        values.push(i32::try_from(row.attempts).unwrap_or(i32::MAX).into());
        values.push(failed_at.into());
        transaction
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await
            .map_err(failed("notify dead letter write"))?;
        moved.push(row.channel.clone());
    }
    transaction
        .commit()
        .await
        .map_err(failed("notify dead letter commit"))?;
    for channel in &moved {
        metrics::counter!("kxed_notify_dead_letters_total", "channel" => channel.clone())
            .increment(1);
    }
    Ok(moved.len() as u64)
}

pub(crate) async fn list<C: ConnectionTrait>(
    db: &C,
    dead_letter_table: &str,
    channel: Option<&str>,
    after: Option<u64>,
    limit: u64,
) -> Result<Vec<DeadLetter>, NotifyError> {
    let filter = if channel.is_some() {
        " AND channel = ?"
    } else {
        ""
    };
    let mut values = vec![Value::from(
        i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX),
    )];
    values.extend(channel.map(Value::from));
    values.push(i64::try_from(limit).unwrap_or(i64::MAX).into());
    select(
        db,
        dead_letter_table,
        &format!("id > ?{filter} ORDER BY id LIMIT ?"),
        values,
    )
    .await
}

/// 按 id 读出死信，不存在的 id 不报错。
async fn by_id<C: ConnectionTrait>(
    db: &C,
    dead_letter_table: &str,
    ids: &[u64],
) -> Result<Vec<DeadLetter>, NotifyError> {
    let values: Vec<Value> = ids
        .iter()
        .map(|id| Value::from(i64::try_from(*id).unwrap_or(i64::MAX)))
        .collect();
    let filter = format!("id IN ({}) ORDER BY id", placeholders(values.len()));
    select(db, dead_letter_table, &filter, values).await
}

async fn select<C: ConnectionTrait>(
    db: &C,
    dead_letter_table: &str,
    filter: &str,
    values: Vec<Value>,
) -> Result<Vec<DeadLetter>, NotifyError> {
    let sql = format!(
        "SELECT id, outbox_id, reason, attempts, failed_at, notification_id, channel, \
         recipient_kind, recipient_id, name, body FROM {dead_letter_table} WHERE {filter}"
    );
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify dead letter read"))?;
    rows.iter()
        .map(|row| {
            let delivery = read_row(row, int(row, 1)?, 5, int32(row, 3)?)?;
            let failed_at = u64::try_from(int(row, 4)?).unwrap_or_default();
            Ok(DeadLetter {
                id: u64::try_from(int(row, 0)?).unwrap_or_default(),
                outbox_id: u64::try_from(delivery.id).unwrap_or_default(),
                notification_id: delivery.notification_id,
                channel: delivery.channel,
                recipient: delivery.recipient,
                name: delivery.name,
                body: delivery.body,
                reason: text(row, 2)?,
                attempts: u32::try_from(delivery.attempts).unwrap_or_default(),
                failed_at: UNIX_EPOCH + Duration::from_millis(failed_at),
            })
        })
        .collect()
}

/// 一次重放的结果。`replayed` 是放回 outbox 的条数；`next` 非空表示因单次上界停下、后面还有死信，把它传给下一次的 `after`；`interrupted` 是中途的存储错误：此前各批已经提交并从死信表删除，`replayed` 仍然有效，同样的参数再调用一次即续接。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadLetterReplay {
    pub replayed: u64,
    pub next: Option<u64>,
    pub interrupted: Option<NotifyError>,
}

/// 重放按新的 outbox 序号重新入队，尝试次数从零开始。只处理调用开始时已有的死信，至多 `max_rows` 条：重放后再次失败的行 id 更大，不会被同一次调用再读到。
pub(crate) async fn replay(
    db: &DatabaseConnection,
    tables: &NotifyTables,
    channel: Option<&str>,
    after: Option<u64>,
    max_rows: u64,
) -> DeadLetterReplay {
    let mut done = DeadLetterReplay::default();
    if let Err(error) = replay_until(db, tables, channel, after, max_rows, &mut done).await {
        done.interrupted = Some(error);
    }
    done
}

/// 按 id 重放；不存在的 id 跳过，`next` 总是空。
pub(crate) async fn replay_ids(
    db: &DatabaseConnection,
    tables: &NotifyTables,
    ids: &[u64],
) -> DeadLetterReplay {
    let mut done = DeadLetterReplay::default();
    for chunk in ids.chunks(REPLAY_CHUNK as usize) {
        let requeued = match by_id(db, &tables.dead_letter, chunk).await {
            Ok(batch) if batch.is_empty() => continue,
            Ok(batch) => requeue(db, tables, &batch)
                .await
                .map(|()| batch.len() as u64),
            Err(error) => Err(error),
        };
        match requeued {
            Ok(count) => done.replayed += count,
            Err(error) => {
                done.interrupted = Some(error);
                break;
            }
        }
    }
    done
}

async fn replay_until(
    db: &DatabaseConnection,
    tables: &NotifyTables,
    channel: Option<&str>,
    after: Option<u64>,
    max_rows: u64,
    done: &mut DeadLetterReplay,
) -> Result<(), NotifyError> {
    let Some(newest) = newest_id(db, &tables.dead_letter).await? else {
        return Ok(());
    };
    let mut cursor = after;
    let mut read = 0_u64;
    while read < max_rows {
        let wanted = REPLAY_CHUNK.min(max_rows - read);
        let mut batch = list(db, &tables.dead_letter, channel, cursor, wanted).await?;
        let full = batch.len() as u64 == wanted;
        batch.retain(|letter| letter.id <= newest);
        let Some(last) = batch.last().map(|letter| letter.id) else {
            return Ok(());
        };
        requeue(db, tables, &batch).await?;
        done.replayed += batch.len() as u64;
        read += batch.len() as u64;
        cursor = Some(last);
        if !full || last >= newest {
            return Ok(());
        }
    }
    // 读满上界不等于后面还有：再探一条，`next` 只在确有剩余时给出。
    let rest = list(db, &tables.dead_letter, channel, cursor, 1).await?;
    if rest.first().is_some_and(|letter| letter.id <= newest) {
        done.next = cursor;
    }
    Ok(())
}

/// 一批死信在一个事务里放回 outbox 并删除。
async fn requeue(
    db: &DatabaseConnection,
    tables: &NotifyTables,
    batch: &[DeadLetter],
) -> Result<(), NotifyError> {
    let created_at = now_ms();
    let transaction = begin(db).await?;
    for letter in batch {
        let row = OutboxDelivery {
            id: 0,
            notification_id: letter.notification_id.clone(),
            channel: letter.channel.clone(),
            recipient: letter.recipient.clone(),
            name: letter.name.clone(),
            body: letter.body.clone(),
            attempts: 0,
        };
        outbox::insert(&transaction, &tables.outbox, &row, created_at, 0).await?;
    }
    let ids: Vec<Value> = batch
        .iter()
        .map(|letter| Value::from(i64::try_from(letter.id).unwrap_or(i64::MAX)))
        .collect();
    let sql = format!(
        "DELETE FROM {} WHERE id IN ({})",
        tables.dead_letter,
        placeholders(ids.len())
    );
    transaction
        .execute_raw(statement(db.get_database_backend(), &sql, ids))
        .await
        .map_err(failed("notify dead letter replay"))?;
    transaction
        .commit()
        .await
        .map_err(failed("notify dead letter replay"))
}

async fn newest_id(
    db: &DatabaseConnection,
    dead_letter_table: &str,
) -> Result<Option<u64>, NotifyError> {
    let sql = format!("SELECT id FROM {dead_letter_table} ORDER BY id DESC LIMIT 1");
    let row = db
        .query_one_raw(statement(db.get_database_backend(), &sql, Vec::new()))
        .await
        .map_err(failed("notify dead letter read"))?;
    row.map(|row| Ok(u64::try_from(int(&row, 0)?).unwrap_or_default()))
        .transpose()
}
