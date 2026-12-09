//! outbox 积压的两种统计：`notify status` 按需精确聚合；relay 每 5 秒刷新的 gauge 每个通道至多数到 [`MAX_COUNTED_PENDING_ROWS`] 行，最早一条走 `(channel, created_at)` 索引取首行，成本不随积压增长。

use super::sql::{failed, int, now_ms, statement, text};
use super::ChannelStatus;
use crate::notify::NotifyError;
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// 积压 gauge 每个通道数到的行数上限：积压超过它时 `kxed_notify_outbox_pending_rows` 报这个值。
pub const MAX_COUNTED_PENDING_ROWS: u64 = 100_000;

/// 全部通道的精确积压，按通道名排序；没有积压的 `push` 与 `registered` 也列出。
pub(crate) async fn exact<'a, C: ConnectionTrait>(
    db: &C,
    outbox_table: &str,
    registered: impl Iterator<Item = &'a str>,
) -> Result<Vec<ChannelStatus>, NotifyError> {
    let now = now_ms();
    let mut channels: BTreeMap<String, (u64, Option<Duration>)> = BTreeMap::new();
    for channel in std::iter::once(crate::notify::channel::PUSH).chain(registered) {
        channels.insert(channel.to_owned(), (0, None));
    }
    let pending =
        format!("SELECT channel, COUNT(*), MIN(created_at) FROM {outbox_table} GROUP BY channel");
    let rows = db.query_all_raw(statement(db.get_database_backend(), &pending, Vec::new()));
    for row in rows.await.map_err(failed("notify status"))? {
        let count = u64::try_from(int(&row, 1)?).unwrap_or_default();
        channels.insert(text(&row, 0)?, (count, Some(waited(now, int(&row, 2)?))));
    }
    Ok(channels
        .into_iter()
        .map(|(channel, (pending, oldest_pending))| status(channel, pending, oldest_pending))
        .collect())
}

/// 这个进程认识的通道各自的积压，行数至多 `cap`。
pub(crate) async fn bounded<'a, C: ConnectionTrait>(
    db: &C,
    outbox_table: &str,
    cap: u64,
    known: impl Iterator<Item = &'a str>,
) -> Result<Vec<ChannelStatus>, NotifyError> {
    let backend = db.get_database_backend();
    let now = now_ms();
    let count = format!(
        "SELECT COUNT(*) FROM (SELECT 1 FROM {outbox_table} WHERE channel = ? LIMIT ?) counted"
    );
    let oldest = format!(
        "SELECT created_at FROM {outbox_table} WHERE channel = ? ORDER BY created_at LIMIT 1"
    );
    let mut channels = Vec::new();
    for channel in known {
        let limit = Value::from(i64::try_from(cap).unwrap_or(i64::MAX));
        let values = vec![Value::from(channel), limit];
        let row = db
            .query_one_raw(statement(backend, &count, values))
            .await
            .map_err(failed("notify backlog"))?;
        let pending = super::sql::count(row)?;
        let first = db
            .query_one_raw(statement(backend, &oldest, vec![channel.into()]))
            .await
            .map_err(failed("notify backlog"))?;
        let oldest_pending = first
            .map(|row| int(&row, 0).map(|created| waited(now, created)))
            .transpose()?;
        channels.push(status(channel.to_owned(), pending, oldest_pending));
    }
    Ok(channels)
}

fn waited(now: i64, created_at: i64) -> Duration {
    Duration::from_millis(u64::try_from(now.saturating_sub(created_at)).unwrap_or_default())
}

fn status(channel: String, pending: u64, oldest_pending: Option<Duration>) -> ChannelStatus {
    ChannelStatus {
        channel,
        pending,
        oldest_pending,
        dead_letters: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{bounded, exact};
    use crate::notify::store::schema::create_statements;
    use crate::notify::store::sql::now_ms;
    use crate::notify::store::{NotifyTables, OUTBOX_TABLE};
    use crate::seaorm::sea_orm::{ConnectOptions, ConnectionTrait, Database};
    use crate::seaorm::SqlDialect;
    use std::time::Duration;

    /// 积压达到上限时 gauge 在上限处截断；未超上限时与精确聚合一致，最早一条按 `created_at` 取最小的一行。
    #[tokio::test]
    async fn the_backlog_gauge_stops_counting_at_its_cap() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.max_connections(1).min_connections(1);
        let db = Database::connect(options).await.unwrap();
        let tables = NotifyTables::default();
        for statement in create_statements(SqlDialect::Sqlite, &tables) {
            db.execute_unprepared(&statement).await.unwrap();
        }
        for created_at in (1..=5).rev() {
            let id = kxed_utils::id::next_id_i64();
            db.execute_unprepared(&format!(
                "INSERT INTO {OUTBOX_TABLE} (id, notification_id, channel, recipient_kind, recipient_id, \
                 name, body, created_at) VALUES ({id}, 'n{created_at}', 'push', 'identity', 'user:1', \
                 'paid', '{{}}', {created_at})"
            ))
            .await
            .unwrap();
        }
        let push = || std::iter::once("push");
        let capped = bounded(&db, OUTBOX_TABLE, 3, push()).await.unwrap();
        assert_eq!((capped.len(), capped[0].pending), (1, 3));
        let before = now_ms();
        let whole = bounded(&db, OUTBOX_TABLE, 10, push()).await.unwrap();
        let after = now_ms();
        assert_eq!(whole[0].pending, 5);
        assert_eq!(
            exact(&db, OUTBOX_TABLE, std::iter::empty()).await.unwrap()[0].pending,
            5
        );
        let age = whole[0].oldest_pending.unwrap();
        let since_first = |now: i64| Duration::from_millis(u64::try_from(now - 1).unwrap());
        assert!(
            since_first(before) <= age && age <= since_first(after),
            "{age:?}"
        );
    }
}
