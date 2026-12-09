use super::outbox;
use super::sql::{begin, bounded, failed, int, now_ms, placeholders, statement, text, DEAD_LETTER};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Value};
use crate::search::SearchError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_REASON_BYTES: usize = 512;
const REPLAY_CHUNK: u64 = 500;

/// 一次重放至多处理的死信数，与运维命令一次运行的行数上界相同：约束的是一次调用占用共享库的时间。
pub const MAX_REPLAY_ROWS: u64 = kxed_core::command::MAX_RUN_ROWS as u64;

/// 放弃自动重试的变更。`seq` 是进入 dead letter 时该 key 的最大序号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetter {
    pub id: u64,
    pub index: String,
    pub key: String,
    pub seq: u64,
    pub reason: String,
    pub attempts: u32,
    pub failed_at: SystemTime,
}

pub(crate) struct Entry {
    pub index: String,
    pub key: String,
    pub seq: i64,
    pub reason: String,
    pub attempts: i64,
}

pub(crate) async fn insert<C: ConnectionTrait>(
    db: &C,
    entries: &[Entry],
) -> Result<(), SearchError> {
    if entries.is_empty() {
        return Ok(());
    }
    let backend = db.get_database_backend();
    let failed_at = now_ms();
    for chunk in entries.chunks(100) {
        let rows = vec!["(?, ?, ?, ?, ?, ?, ?)"; chunk.len()].join(", ");
        let sql = format!(
            "INSERT INTO {DEAD_LETTER} (id, index_name, item_key, seq, reason, attempts, failed_at) VALUES {rows}"
        );
        let mut values = Vec::with_capacity(chunk.len() * 7);
        for entry in chunk {
            values.push(Value::from(kxed_utils::id::next_id_i64()));
            values.push(Value::from(entry.index.clone()));
            values.push(Value::from(entry.key.clone()));
            values.push(Value::from(entry.seq));
            values.push(Value::from(bounded(&entry.reason, MAX_REASON_BYTES)));
            values.push(Value::from(
                i32::try_from(entry.attempts).unwrap_or(i32::MAX),
            ));
            values.push(Value::from(failed_at));
        }
        db.execute_raw(statement(backend, &sql, values))
            .await
            .map_err(failed("search dead letter write"))?;
    }
    Ok(())
}

/// `insert` 所在事务提交之后调用，回滚的写入不计数。
pub(crate) fn counted(entries: &[Entry]) {
    for entry in entries {
        metrics::counter!("kxed_search_dead_letters_total", "index" => entry.index.clone())
            .increment(1);
    }
}

/// 把仍由本令牌持有的 outbox 行移入 dead letter，删除与写入在同一事务里完成。租约到期后已被他人接手的条目删除 0 行，去向由接手者决定，这里不为它写 dead letter。
/// 常见情况是全部仍持有，一条整批 DELETE 就够；逐 key 删除只在有行被接手时执行，慢库上满批不会拖过租约。
pub(crate) async fn move_claimed(
    db: &DatabaseConnection,
    token: &str,
    dead: Vec<(Entry, Vec<i64>)>,
) -> Result<(), SearchError> {
    if dead.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = dead
        .iter()
        .flat_map(|(_, ids)| ids.iter().copied())
        .collect();
    let transaction = begin(db).await?;
    if outbox::delete(&transaction, token, &ids).await? == ids.len() as u64 {
        let held: Vec<Entry> = dead.into_iter().map(|(entry, _)| entry).collect();
        insert(&transaction, &held).await?;
        transaction
            .commit()
            .await
            .map_err(failed("search dead letter commit"))?;
        counted(&held);
        return Ok(());
    }
    transaction
        .rollback()
        .await
        .map_err(failed("search dead letter rollback"))?;
    let transaction = begin(db).await?;
    let mut held = Vec::with_capacity(dead.len());
    for (entry, ids) in dead {
        if outbox::delete(&transaction, token, &ids).await? > 0 {
            held.push(entry);
        }
    }
    insert(&transaction, &held).await?;
    transaction
        .commit()
        .await
        .map_err(failed("search dead letter commit"))?;
    counted(&held);
    Ok(())
}

pub(crate) async fn list<C: ConnectionTrait>(
    db: &C,
    index: &str,
    after: Option<u64>,
    limit: u64,
) -> Result<Vec<DeadLetter>, SearchError> {
    let after = i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX);
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let values = vec![index.into(), after.into(), limit.into()];
    select(db, "id > ? ORDER BY id LIMIT ?", values).await
}

/// 按 id 读出 `index` 里的死信，不存在或属于别的索引的 id 不报错。
async fn by_id<C: ConnectionTrait>(
    db: &C,
    index: &str,
    ids: &[u64],
) -> Result<Vec<DeadLetter>, SearchError> {
    let mut values = vec![Value::from(index)];
    values.extend(
        ids.iter()
            .map(|id| Value::from(i64::try_from(*id).unwrap_or(i64::MAX))),
    );
    let filter = format!("id IN ({}) ORDER BY id", placeholders(ids.len()));
    select(db, &filter, values).await
}

async fn select<C: ConnectionTrait>(
    db: &C,
    filter: &str,
    values: Vec<Value>,
) -> Result<Vec<DeadLetter>, SearchError> {
    let backend = db.get_database_backend();
    let sql = format!(
        "SELECT id, index_name, item_key, seq, reason, attempts, failed_at FROM {DEAD_LETTER} \
         WHERE index_name = ? AND {filter}"
    );
    let rows = db
        .query_all_raw(statement(backend, &sql, values))
        .await
        .map_err(failed("search dead letter read"))?;
    rows.iter()
        .map(|row| {
            let attempts = row
                .try_get_by_index::<i32>(5)
                .map_err(|error| SearchError::database("search dead letter read", &error))?;
            let failed_at = u64::try_from(int(row, 6)?).unwrap_or_default();
            Ok(DeadLetter {
                id: u64::try_from(int(row, 0)?).unwrap_or_default(),
                index: text(row, 1)?,
                key: text(row, 2)?,
                seq: u64::try_from(int(row, 3)?).unwrap_or_default(),
                reason: text(row, 4)?,
                attempts: u32::try_from(attempts).unwrap_or_default(),
                failed_at: UNIX_EPOCH + Duration::from_millis(failed_at),
            })
        })
        .collect()
}

pub(crate) async fn count<C: ConnectionTrait>(db: &C, index: &str) -> Result<u64, SearchError> {
    let backend = db.get_database_backend();
    let sql = format!("SELECT COUNT(*) FROM {DEAD_LETTER} WHERE index_name = ?");
    let row = db
        .query_one_raw(statement(backend, &sql, vec![index.into()]))
        .await
        .map_err(failed("search dead letter count"))?;
    let count = match row {
        Some(row) => int(&row, 0)?,
        None => 0,
    };
    Ok(u64::try_from(count).unwrap_or_default())
}

/// 一次重放的结果。`replayed` 是重新入队的 key 数；`next` 非空表示因单次上界停下、后面还有死信，把它传给下一次的 `after`；`interrupted` 是中途的存储错误：此前各批已经提交并从死信表删除，`replayed` 仍然有效，`next` 为空，同样的参数再调用一次即续接。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadLetterReplay {
    pub replayed: u64,
    pub next: Option<u64>,
    pub interrupted: Option<SearchError>,
}

/// 重放按新序号重新入队：relay 回读当前业务行，所以重放的是最新状态而不是失败时的快照。
/// 只处理调用开始时已有的死信，至多读 `max_rows` 条：重放后再次失败的行 id 更大，不会被同一次调用再读到。
pub(crate) async fn replay(
    db: &DatabaseConnection,
    index: &str,
    after: Option<u64>,
    max_rows: u64,
) -> DeadLetterReplay {
    let mut done = DeadLetterReplay::default();
    if let Err(error) = replay_until(db, index, after, max_rows, &mut done).await {
        done.interrupted = Some(error);
    }
    done
}

/// 按 id 重放；不存在或属于别的索引的 id 跳过，`next` 总是空。
pub(crate) async fn replay_ids(
    db: &DatabaseConnection,
    index: &str,
    ids: &[u64],
) -> DeadLetterReplay {
    let mut done = DeadLetterReplay::default();
    for chunk in ids.chunks(REPLAY_CHUNK as usize) {
        let requeued = match by_id(db, index, chunk).await {
            Ok(batch) if batch.is_empty() => continue,
            Ok(batch) => requeue(db, &batch).await,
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
    index: &str,
    after: Option<u64>,
    max_rows: u64,
    done: &mut DeadLetterReplay,
) -> Result<(), SearchError> {
    let Some(newest) = newest_id(db, index).await? else {
        return Ok(());
    };
    let mut cursor = after;
    let mut read = 0_u64;
    while read < max_rows {
        let wanted = REPLAY_CHUNK.min(max_rows - read);
        let mut batch = list(db, index, cursor, wanted).await?;
        let full = batch.len() as u64 == wanted;
        batch.retain(|letter| letter.id <= newest);
        let Some(last) = batch.last().map(|letter| letter.id) else {
            return Ok(());
        };
        done.replayed += requeue(db, &batch).await?;
        read += batch.len() as u64;
        cursor = Some(last);
        if !full || last >= newest {
            return Ok(());
        }
    }
    // 读满上界不等于后面还有：再探一条，`next` 只在确有剩余时给出。
    let rest = list(db, index, cursor, 1).await?;
    if rest.first().is_some_and(|letter| letter.id <= newest) {
        done.next = cursor;
    }
    Ok(())
}

/// 一批死信在一个事务里放回 outbox 并删除，返回重新入队的 key 数。
async fn requeue(db: &DatabaseConnection, batch: &[DeadLetter]) -> Result<u64, SearchError> {
    let mut changes: Vec<(String, String)> = Vec::with_capacity(batch.len());
    for letter in batch {
        if !changes.iter().any(|(_, key)| key == &letter.key) {
            changes.push((letter.index.clone(), letter.key.clone()));
        }
    }
    let ids: Vec<Value> = batch
        .iter()
        .map(|letter| Value::from(i64::try_from(letter.id).unwrap_or(i64::MAX)))
        .collect();
    let sql = format!(
        "DELETE FROM {DEAD_LETTER} WHERE id IN ({})",
        placeholders(ids.len())
    );
    let transaction = begin(db).await?;
    outbox::record(&transaction, &changes).await?;
    transaction
        .execute_raw(statement(db.get_database_backend(), &sql, ids))
        .await
        .map_err(failed("search dead letter replay"))?;
    transaction
        .commit()
        .await
        .map_err(failed("search dead letter replay"))?;
    Ok(changes.len() as u64)
}

async fn newest_id(db: &DatabaseConnection, index: &str) -> Result<Option<u64>, SearchError> {
    let backend = db.get_database_backend();
    let sql = format!("SELECT id FROM {DEAD_LETTER} WHERE index_name = ? ORDER BY id DESC LIMIT 1");
    let row = db
        .query_one_raw(statement(backend, &sql, vec![index.into()]))
        .await
        .map_err(failed("search dead letter read"))?;
    row.map(|row| Ok(u64::try_from(int(&row, 0)?).unwrap_or_default()))
        .transpose()
}
