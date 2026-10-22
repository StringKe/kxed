//! 持久终态记录的宽限期：`prune` 只删除 `expires + result_ttl` 已到的记录，物理留存最长约 2×`result_ttl`。
//! 驱动用小 ttl 持续写入持久 Task，每秒采样存储占用，并在撤负载后等记录被回收。

use super::Work;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use fred::interfaces::{ClientLike, ServerInterface};
use fred::prelude::{Builder, Config};
use fred::types::InfoKind;
use kxed::app::AppCtxAccess as _;
use kxed::serde_json::json;
use kxed::task::AppCtxTasks as _;
use kxed::App;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const REDIS_URL_ENV: &str = "KXED_BENCH_SATURATE_REDIS_URL";
const SQL_URL_ENV: &str = "KXED_BENCH_SATURATE_TASK_PG_URL";
const RESULT_TTL: Duration = Duration::from_secs(5);
const WORKERS: usize = 32;
const PADDING: usize = 4_096;
const LANE: u8 = 4;
/// 清理一轮最多等到 `expires + result_ttl` 加两个清理周期；负载停止后至少等这么久再采样。
const RECLAIM: Duration = Duration::from_secs(20);
const RECORDS_SLACK: u64 = 256;

#[derive(Clone, Copy)]
pub(in crate::drivers) enum Backend {
    Redis,
    Sql,
}

#[derive(Clone, Copy)]
struct Footprint {
    bytes: u64,
    records: u64,
}

enum Meter {
    Redis(fred::clients::Client),
    Sql(DatabaseConnection),
}

impl Meter {
    async fn connect(backend: Backend, url: &str) -> Result<Self, String> {
        match backend {
            Backend::Redis => {
                let url =
                    url.replacen("valkey://", "redis://", 1)
                        .replacen("valkeys://", "rediss://", 1);
                let config =
                    Config::from_url(&url).map_err(|error| format!("{REDIS_URL_ENV}: {error}"))?;
                let client = Builder::from_config(config)
                    .build()
                    .map_err(|error| format!("meter Redis: {error}"))?;
                client.connect();
                client
                    .wait_for_connect()
                    .await
                    .map_err(|error| format!("meter Redis connect: {error}"))?;
                Ok(Self::Redis(client))
            }
            Backend::Sql => Database::connect(url)
                .await
                .map(Self::Sql)
                .map_err(|error| format!("meter SQL connect: {error}")),
        }
    }

    /// Redis 取整库 `used_memory` 与键数；SQL 取 `kxed_task%` 各表（含索引与 TOAST）的总大小与 `kxed_task_records` 行数。
    async fn measure(&self) -> Result<Footprint, String> {
        match self {
            Self::Redis(client) => {
                let info: String = client
                    .info(Some(InfoKind::Memory))
                    .await
                    .map_err(|error| format!("INFO memory: {error}"))?;
                let bytes = info
                    .lines()
                    .find_map(|line| line.strip_prefix("used_memory:"))
                    .and_then(|value| value.trim().parse().ok())
                    .ok_or("INFO memory has no used_memory")?;
                let records: u64 = client
                    .dbsize()
                    .await
                    .map_err(|error| format!("DBSIZE: {error}"))?;
                Ok(Footprint { bytes, records })
            }
            Self::Sql(connection) => {
                let row = connection
                    .query_one_raw(Statement::from_string(
                        DbBackend::Postgres,
                        "SELECT (SELECT COALESCE(SUM(pg_total_relation_size(c.oid)), 0)::bigint FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = current_schema() AND c.relkind = 'r' AND c.relname LIKE 'kxed_task%') AS bytes, (SELECT COUNT(*) FROM kxed_task_records)::bigint AS records",
                    ))
                    .await
                    .map_err(|error| format!("SQL footprint: {error}"))?
                    .ok_or("SQL footprint returned no row")?;
                let bytes: i64 = row
                    .try_get("", "bytes")
                    .map_err(|error| error.to_string())?;
                let records: i64 = row
                    .try_get("", "records")
                    .map_err(|error| error.to_string())?;
                Ok(Footprint {
                    bytes: bytes as u64,
                    records: records as u64,
                })
            }
        }
    }
}

pub(in crate::drivers) async fn terminal_grace(
    backend: Backend,
    window: Duration,
) -> Result<Report, String> {
    let (env, label) = match backend {
        Backend::Redis => (REDIS_URL_ENV, "redis"),
        Backend::Sql => (SQL_URL_ENV, "sql"),
    };
    let url = std::env::var(env).map_err(|_| format!("{env} unset"))?;
    let meter = Meter::connect(backend, &url).await?;
    let mut loader = kxed::config::ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("server.tcp.bind", json!("127.0.0.1:0")),
        ("server.udp.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!(url)),
        (
            "tasks.storage.namespace",
            json!(format!("saturate-l40-{}", std::process::id())),
        ),
        ("tasks.results.ttl", json!("5s")),
        ("tasks.results.items", json!(262_144)),
    ] {
        loader = loader
            .with_override(path, &value)
            .map_err(|error| error.to_string())?;
    }
    let running = App::new()
        .config(loader)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let ctx = running.app().clone();
    let baseline = meter.measure().await?;

    let submitted = Arc::new(AtomicU64::new(0));
    let series = Arc::new(Mutex::new(Vec::<Footprint>::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (series, stop) = (series.clone(), stop.clone());
        let meter = Arc::new(meter);
        let sampling = meter.clone();
        let handle = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            while !stop.load(Ordering::Relaxed) {
                tick.tick().await;
                if let Ok(sample) = sampling.measure().await {
                    series
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .push(sample);
                }
            }
        });
        (handle, meter)
    };
    let load = {
        let (ctx, submitted) = (ctx.clone(), submitted.clone());
        move || -> LoadFuture {
            let (ctx, submitted) = (ctx.clone(), submitted.clone());
            Box::pin(async move {
                let work = Work::new(LANE, Duration::ZERO, PADDING);
                let Some(handle) = super::admission(ctx.submit(work).max_result(64).await)? else {
                    return Ok(Outcome::Rejected);
                };
                super::succeeded(&handle).await?;
                submitted.fetch_add(1, Ordering::Relaxed);
                Ok(Outcome::Accepted)
            })
        }
    };
    let probe = {
        let ctx = ctx.clone();
        async move {
            let handle = super::admit_eventually(|| {
                ctx.submit(Work::new(LANE, Duration::ZERO, PADDING))
                    .max_result(64)
            })
            .await?;
            super::succeeded(&handle).await
        }
    };
    let plan = Plan {
        concurrency: WORKERS,
        p99_limit: Duration::from_secs(2),
        overflow: Overflow::Unbounded,
    };
    let started = std::time::Instant::now();
    let report = saturate(window, plan, load, probe).await;
    let loaded_for = started.elapsed();
    tokio::time::sleep(RECLAIM).await;
    stop.store(true, Ordering::Relaxed);
    let _ = sampler.0.await;
    let after = sampler.1.measure().await?;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown?;

    let series = series
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    let peak_bytes = series.iter().map(|sample| sample.bytes).max().unwrap_or(0);
    let peak_records = series
        .iter()
        .map(|sample| sample.records)
        .max()
        .unwrap_or(0);
    let loaded = series.len().min(loaded_for.as_secs() as usize);
    let steady = &series[loaded.saturating_sub(loaded / 4)..loaded];
    let steady_records = median(steady.iter().map(|sample| sample.records));
    let steady_bytes = median(steady.iter().map(|sample| sample.bytes));
    let total = submitted.load(Ordering::Relaxed);
    let rate = total as f64 / loaded_for.as_secs_f64();
    println!(
        "STORE L40-{label} ttl={RESULT_TTL:?} window={window:?} submitted={total} rate_per_s={rate:.0} padding_bytes={PADDING} baseline_bytes={} baseline_records={} peak_bytes={peak_bytes} peak_records={peak_records} steady_median_bytes={steady_bytes} steady_median_records={steady_records} expected_records_2x_ttl={:.0} after_reclaim_bytes={} after_reclaim_records={}",
        baseline.bytes, baseline.records, rate * RESULT_TTL.as_secs_f64() * 2.0, after.bytes, after.records,
    );
    if after.records > baseline.records + RECORDS_SLACK {
        return Err(format!(
            "{} records were still stored {RECLAIM:?} after the load stopped, baseline {}",
            after.records, baseline.records
        ));
    }
    Ok(report)
}

fn median(values: impl Iterator<Item = u64>) -> u64 {
    let mut values: Vec<u64> = values.collect();
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}
