use super::support::{config_values, payload, text, IO_LIMIT};
use super::tasks::Submitter;
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::seaorm::{transaction, DatabaseConnection, SeaOrmPlugin};
use kxed::serde_json::json;
use kxed::{App, AppErr};
use kxed_bench::histogram::Histogram;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VALUE_BYTES: usize = 64;
const BUSY: &str = "database_busy";
const PAUSE_ENV: &str = "KXED_BENCH_SURFACES_S27_BUSINESS_PAUSE_MS";
const DEFAULT_PAUSE_MS: u64 = 20;
const CREATE_SQL: &str =
    "CREATE TABLE IF NOT EXISTS kxed_surfaces_s27 (id TEXT PRIMARY KEY, value BLOB NOT NULL)";
const UPSERT_SQL: &str = "INSERT INTO kxed_surfaces_s27 (id, value) VALUES (?, ?) ON CONFLICT(id) DO UPDATE SET value = excluded.value";
const SELECT_SQL: &str = "SELECT value FROM kxed_surfaces_s27 WHERE id = ?";

/// 偶数下标的客户端做业务写事务（每次提交后停 `KXED_BENCH_SURFACES_S27_BUSINESS_PAUSE_MS`，缺省 20ms，0 是背靠背的写满写锁），奇数下标提交并等待持久 Task；
/// kxed 模式业务库与 Task 存储是同一个 SQLite 文件，split 模式的 `tasks.storage.url` 指向另一个文件，两种模式的差值是同文件写者争用的成本。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let pause = match std::env::var(PAUSE_ENV) {
        Ok(value) => value
            .parse::<u64>()
            .map_err(|_| format!("{PAUSE_ENV} must be milliseconds"))?,
        Err(_) => DEFAULT_PAUSE_MS,
    };
    let shared = match mode.as_str() {
        "kxed" => true,
        "split" => false,
        other => return Err(format!("S27 has no mode {other}")),
    };
    let storage = tempfile::tempdir().map_err(text)?;
    let url = |name: &str| format!("sqlite://{}?mode=rwc", storage.path().join(name).display());
    let task_url = if shared {
        url("app.sqlite")
    } else {
        url("tasks.sqlite")
    };
    let running = App::new()
        .config(config_values(&[
            ("database.url", json!(url("app.sqlite"))),
            ("database.sqlite_journal_mode", json!("wal")),
            ("tasks.storage.url", json!(task_url)),
            ("tasks.concurrency", json!(16)),
            ("tasks.map.per_root_in_flight", json!(8)),
            ("tasks.results.items", json!(16_384)),
        ])?)
        .plugin(SeaOrmPlugin::new())
        .task_concurrency(16)
        .start()
        .await
        .map_err(text)?;
    let ctx = running.app().clone();
    let Some(database) = running.state::<DatabaseConnection>() else {
        let _ = running.shutdown().await;
        return Err("DatabaseConnection missing from the assembly".into());
    };
    database
        .execute_unprepared(CREATE_SQL)
        .await
        .map_err(text)?;
    let stats = Arc::new(Stats::default());
    let reported = stats.clone();
    let (prefix, opened) = (Uuid::new_v4(), Arc::new(AtomicU64::new(0)));
    let stop: StopFuture = Box::pin(async move {
        let stopped = running.shutdown().await.map_err(text);
        drop(storage);
        stopped
    });
    Ok(Target::new(
        move || {
            let (ctx, database, stats) = (ctx.clone(), database.clone(), stats.clone());
            let index = opened.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                Ok(if index % 2 == 0 {
                    Box::new(Business {
                        database,
                        id: format!("kxed:surfaces:s27:{prefix}:{index}"),
                        sequence: 0,
                        pause: Duration::from_millis(pause),
                        stats,
                    }) as Box<dyn Client>
                } else {
                    Box::new(Queued {
                        submitter: Submitter::new(ctx),
                        stats,
                    })
                })
            })
        },
        stop,
    )
    .with_extras(move || reported.report()))
}

/// 两类客户端各自的吞吐、延迟与失败：整面的分位延迟是两类混在一起的，争用落在哪一类要在这里分开看。
#[derive(Default)]
struct Stats {
    started: std::sync::OnceLock<Instant>,
    business: Kind,
    queued: Kind,
}

#[derive(Default)]
struct Kind {
    done: AtomicU64,
    busy: AtomicU64,
    failed: AtomicU64,
    latency: Histogram,
}

impl Kind {
    fn finish(&self, started: Instant, outcome: &Result<Outcome, String>) {
        match outcome {
            Ok(Outcome::Accepted) => {
                self.done.fetch_add(1, Ordering::Relaxed);
                self.latency.record(started.elapsed());
            }
            Ok(Outcome::Rejected) => {
                self.busy.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                self.failed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn report(&self, name: &str, seconds: f64, into: &mut BTreeMap<String, f64>) {
        let micros = |quantile| self.latency.quantile(quantile).as_micros() as f64;
        into.insert(
            format!("{name}_ops_per_second"),
            self.done.load(Ordering::Relaxed) as f64 / seconds,
        );
        into.insert(format!("{name}_p50_us"), micros(0.5));
        into.insert(format!("{name}_p99_us"), micros(0.99));
        into.insert(
            format!("{name}_rejected"),
            self.busy.load(Ordering::Relaxed) as f64,
        );
        into.insert(
            format!("{name}_errors"),
            self.failed.load(Ordering::Relaxed) as f64,
        );
    }
}

impl Stats {
    /// 速率按首次调用到读取的墙钟算，含预热与恢复窗口；两种模式口径相同，只用来看比值。
    fn report(&self) -> BTreeMap<String, f64> {
        let seconds = self
            .started
            .get()
            .map_or(1.0, |at| at.elapsed().as_secs_f64().max(1e-3));
        let mut extras = BTreeMap::new();
        self.business.report("business", seconds, &mut extras);
        self.queued.report("task", seconds, &mut extras);
        extras
    }
}

struct Business {
    database: Arc<DatabaseConnection>,
    id: String,
    sequence: u64,
    pause: Duration,
    stats: Arc<Stats>,
}

impl Business {
    /// 与应用代码同一条路径：`transaction` 在 SQLite 上以 `BEGIN IMMEDIATE` 开始，只试一次，BUSY 因此原样暴露而不被重放掩盖。
    async fn write(&mut self) -> Result<Outcome, String> {
        self.sequence += 1;
        let bytes = payload(self.sequence, VALUE_BYTES);
        let id = self.id.clone();
        let written = transaction(&self.database, 1, |txn| {
            let (id, bytes) = (id.clone(), bytes.clone());
            async move {
                let upsert = Statement::from_sql_and_values(
                    DbBackend::Sqlite,
                    UPSERT_SQL,
                    [id.clone().into(), bytes.clone().into()],
                );
                txn.execute_raw(upsert).await?;
                let select =
                    Statement::from_sql_and_values(DbBackend::Sqlite, SELECT_SQL, [id.into()]);
                let row = txn.query_one_raw(select).await?;
                let read: Option<Vec<u8>> = row.and_then(|row| row.try_get("", "value").ok());
                if read.as_deref() != Some(bytes.as_slice()) {
                    return Err(AppErr::invariant("S27 read back a different value"));
                }
                Ok(())
            }
        });
        match tokio::time::timeout(IO_LIMIT, written)
            .await
            .map_err(|_| "business write timed out".to_string())?
        {
            Ok(()) => Ok(Outcome::Accepted),
            Err(error) if error.code() == Some(BUSY) => Ok(Outcome::Rejected),
            Err(error) => Err(format!("business write {}: {error}", self.id)),
        }
    }
}

impl Client for Business {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.stats.started.get_or_init(Instant::now);
            let started = Instant::now();
            let outcome = self.write().await;
            self.stats.business.finish(started, &outcome);
            tokio::time::sleep(self.pause).await;
            outcome
        })
    }
}

struct Queued {
    submitter: Submitter,
    stats: Arc<Stats>,
}

impl Client for Queued {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.stats.started.get_or_init(Instant::now);
            let started = Instant::now();
            let outcome = self.submitter.call().await;
            self.stats.queued.finish(started, &outcome);
            outcome
        })
    }
}
