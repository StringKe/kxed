use super::model::{create_table, Item};
use super::{accepted, database, rejected};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugins::analytics::RawQuery;
use kxed::plugins::seaorm::SqlDialect;
use kxed::plugins::search::{
    DatabaseEngine, Scope, Search, SearchRequest, SortOrder, MAX_LIMIT, MAX_WINDOW,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const ROWS: u32 = 5_000;
const RAW_SURPLUS: u32 = 2_000;
const PROBE_ROWS: u32 = 10;

struct Queries {
    search: Search<DatabaseEngine>,
    series: String,
    turn: AtomicU64,
}

fn request() -> SearchRequest {
    SearchRequest::new(Scope::global())
        .text("item 1")
        .sort("views", SortOrder::Desc)
}

impl Queries {
    /// 按 `turn` 轮换：单页上限与窗口上限的恰好值，超出一条的页，最大偏移，原生 SQL 的行数上限与上限加一。
    async fn once(self: Arc<Self>) -> Result<Outcome, String> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        let max_rows = self.search.limits().max_rows;
        let page = |offset: u32, limit: u32| request().page(offset, limit);
        match turn % 8 {
            0 => accepted(
                self.search.keys::<Item>(page(0, MAX_LIMIT)).await,
                "a page at the limit cap",
            ),
            1 => accepted(
                self.search
                    .keys::<Item>(page(MAX_WINDOW - MAX_LIMIT, MAX_LIMIT))
                    .await,
                "a page ending at the window cap",
            ),
            2 => rejected(
                self.search.keys::<Item>(page(0, MAX_LIMIT + 1)).await,
                "a page over the limit cap",
            ),
            3 => rejected(
                self.search
                    .keys::<Item>(page(MAX_WINDOW - MAX_LIMIT + 1, MAX_LIMIT))
                    .await,
                "a page over the window cap",
            ),
            4 => rejected(
                self.search.keys::<Item>(page(u32::MAX, MAX_LIMIT)).await,
                "a page at the largest offset",
            ),
            5 => self.raw_at_cap(max_rows).await,
            6 => rejected(
                self.search
                    .raw(RawQuery::new(self.series.as_str()).limit(max_rows + 1))
                    .await,
                "a raw query over the row cap",
            ),
            _ => accepted(
                self.search.search::<Item>(page(0, 100)).await,
                "a hydrated page",
            ),
        }
    }

    async fn raw_at_cap(&self, max_rows: u32) -> Result<Outcome, String> {
        let query = RawQuery::new(self.series.as_str()).limit(max_rows);
        match self.search.raw(query).await {
            Ok(rows) if rows.rows.len() == max_rows as usize && rows.truncated => {
                Ok(Outcome::Accepted)
            }
            Ok(rows) => Err(format!(
                "a raw query at the row cap returned {} rows, truncated {}",
                rows.rows.len(),
                rows.truncated
            )),
            Err(error) => Err(format!("a raw query at the row cap was refused: {error}")),
        }
    }
}

pub(crate) async fn query_limits(window: Duration) -> Result<Report, String> {
    let dir = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let db = database(&dir).await?;
    create_table(&db, ROWS).await?;
    let search = Search::new(DatabaseEngine::new(db.clone(), SqlDialect::Sqlite), db);
    let series = format!(
        "WITH RECURSIVE series(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM series WHERE n < {}) SELECT n FROM series",
        search.limits().max_rows + RAW_SURPLUS
    );
    let queries = Arc::new(Queries {
        search,
        series,
        turn: AtomicU64::new(0),
    });
    let load = {
        let queries = queries.clone();
        move || -> LoadFuture {
            let queries = queries.clone();
            Box::pin(async move { queries.once().await })
        }
    };
    let probe = {
        let queries = queries.clone();
        async move {
            let hits = queries
                .search
                .keys::<Item>(request().page(0, 20))
                .await
                .map_err(|error| format!("recovered search: {error}"))?;
            if hits.keys.is_empty() {
                return Err("recovered search returned no keys".to_owned());
            }
            let raw = RawQuery::new(queries.series.as_str()).limit(PROBE_ROWS);
            let rows = queries
                .search
                .raw(raw)
                .await
                .map_err(|error| format!("recovered raw query: {error}"))?;
            if rows.rows.len() == PROBE_ROWS as usize {
                Ok(())
            } else {
                Err(format!(
                    "recovered raw query returned {} rows",
                    rows.rows.len()
                ))
            }
        }
    };
    let plan = Plan {
        concurrency: 8,
        p99_limit: Duration::from_millis(200),
        overflow: Overflow::Rejects,
    };
    saturate(window, plan, load, probe).await
}
