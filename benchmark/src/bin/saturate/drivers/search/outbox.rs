use super::engine::Capped;
use super::model::{add_oversized, create_table, item, Item};
use super::{accepted, busy, database, rejected};
use crate::run::{long_cycle, saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, DatabaseConnection, TransactionTrait,
};
use kxed::plugins::search::sync::{self, SyncRegistry, SyncRelay, SyncSettings, MAX_KEY_BYTES};
use kxed::plugins::search::{Search, SearchError, Searchable};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NORMAL_ROWS: u32 = 256;
const OVERSIZED_ROWS: u32 = 16;
const OVERSIZED_BASE: i64 = 1_000_000;
const BATCH_BYTES: u64 = 4_096;
/// 每个超大文档进一条 dead letter 行，限速让该表在窗口内保持小规模。
const OVERSIZED_PER_SECOND: u64 = 50;
const DRAIN_LIMIT: Duration = Duration::from_secs(8);

struct Mix {
    db: Arc<DatabaseConnection>,
    relay: SyncRelay<Capped>,
    started: Instant,
    oversized: AtomicU64,
    turn: AtomicU64,
    edge_key: String,
    long_key: String,
}

impl Mix {
    fn paced_oversized(&self) -> bool {
        let budget = self.started.elapsed().as_millis() as u64 * OVERSIZED_PER_SECOND / 1_000;
        self.oversized
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |issued| {
                (issued < budget).then_some(issued + 1)
            })
            .is_ok()
    }

    /// 按 `turn` 轮换：普通变更、恰好 255 字节的 key、256 字节的 key、超过引擎单批字节上限的文档，穿插 relay 轮次。
    async fn once(self: Arc<Self>) -> Result<Outcome, String> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        match turn % 8 {
            3 | 7 => self.round().await,
            4 => accepted(
                self.relay
                    .search()
                    .record_change(&*self.db, Item::INDEX, &self.edge_key)
                    .await,
                "a key of 255 bytes",
            ),
            5 => rejected(
                self.relay
                    .search()
                    .record_change(&*self.db, Item::INDEX, &self.long_key)
                    .await,
                "a key of 256 bytes",
            ),
            6 if self.paced_oversized() => {
                let id = OVERSIZED_BASE + (turn % u64::from(OVERSIZED_ROWS)) as i64 + 1;
                let recorded = self
                    .relay
                    .search()
                    .record_change(&*self.db, Item::INDEX, &id.to_string())
                    .await;
                match accepted(recorded, "an oversized change")? {
                    Outcome::Accepted => self.round().await,
                    Outcome::Rejected => Ok(Outcome::Rejected),
                }
            }
            _ => self.write(turn).await,
        }
    }

    /// 业务行与 outbox 行同一事务提交。
    async fn write(&self, turn: u64) -> Result<Outcome, String> {
        let id = (turn % u64::from(NORMAL_ROWS)) as i64 + 1;
        let transaction = match self.db.begin().await {
            Ok(transaction) => transaction,
            Err(error) => return busy(&error, "begin"),
        };
        let updated = item::ActiveModel {
            id: Set(id),
            title: Set(format!("item {id} rev {turn}")),
            views: Set(turn as i64),
        }
        .update(&transaction)
        .await;
        if let Err(error) = updated {
            return busy(&error, "update");
        }
        let recorded = self
            .relay
            .search()
            .record_change(&transaction, Item::INDEX, &id.to_string())
            .await;
        if matches!(accepted(recorded, "record_change")?, Outcome::Rejected) {
            return Ok(Outcome::Rejected);
        }
        match transaction.commit().await {
            Ok(()) => Ok(Outcome::Accepted),
            Err(error) => busy(&error, "commit"),
        }
    }

    /// 本轮有文档因超过引擎单批字节上限进入 dead letter 时计为拒绝；`Unavailable` 的轮次已交还租约，同样计为拒绝。
    async fn round(&self) -> Result<Outcome, String> {
        match self.relay.run_once().await {
            Ok(report) if report.dead_lettered > 0 => Ok(Outcome::Rejected),
            Ok(_) => Ok(Outcome::Accepted),
            Err(SearchError::Unavailable) => Ok(Outcome::Rejected),
            Err(error) => Err(format!("relay round: {error}")),
        }
    }
}

pub(crate) async fn outbox_batches(window: Duration) -> Result<Report, String> {
    let dir = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let db = database(&dir).await?;
    sync::migrate(&db)
        .await
        .map_err(|error| format!("sync migrate: {error}"))?;
    create_table(&db, NORMAL_ROWS).await?;
    add_oversized(&db, OVERSIZED_BASE, OVERSIZED_ROWS).await?;
    let settings = SyncSettings {
        batch_size: 500,
        lease: Duration::from_secs(10),
        poll_interval: Duration::from_millis(10),
        max_backoff: Duration::from_millis(100),
        max_attempts: 3,
        import_page_size: 500,
    };
    let search = Search::new(Capped::new(BATCH_BYTES), db.clone()).with_sync_settings(settings);
    let registry = SyncRegistry::new().register::<Item>();
    let mix = Arc::new(Mix {
        db,
        relay: SyncRelay::new(Arc::new(search), Arc::new(registry)),
        started: Instant::now(),
        oversized: AtomicU64::new(0),
        turn: AtomicU64::new(0),
        edge_key: "9".repeat(MAX_KEY_BYTES),
        long_key: "9".repeat(MAX_KEY_BYTES + 1),
    });
    let load = {
        let mix = mix.clone();
        move || -> LoadFuture {
            let mix = mix.clone();
            Box::pin(async move { mix.once().await })
        }
    };
    let probe = {
        let mix = mix.clone();
        async move {
            mix.relay
                .drain_for(DRAIN_LIMIT)
                .await
                .map_err(|error| format!("recovery drain: {error}"))?;
            let status = mix
                .relay
                .search()
                .sync_status(Item::INDEX)
                .await
                .map_err(|error| format!("recovery sync_status: {error}"))?;
            if status.pending == 0 {
                Ok(())
            } else {
                Err(format!(
                    "{} changes still pending after the drain",
                    status.pending
                ))
            }
        }
    };
    let plan = Plan {
        concurrency: 8,
        p99_limit: Duration::from_millis(100),
        overflow: Overflow::Rejects,
    };
    saturate(long_cycle(window), plan, load, probe).await
}
