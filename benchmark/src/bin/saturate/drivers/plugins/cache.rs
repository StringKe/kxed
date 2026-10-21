use super::config;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::cache::{Cache, CacheError, CachePlugin, CacheUsage, CacheValue};
use kxed::serde_json::json;
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const CAPACITY_BYTES: u64 = 64 * 1024 * 1024;
const ENTRIES: u64 = 65_536;
/// 每条按 `CAPACITY_BYTES / ENTRIES` = 1KiB 计重，条目上限与字节预算同时顶满。
const VALUE_BYTES: usize = 512;

/// 常规写入用递增 key，条目数持续越过 65536 并按容量淘汰；每 16 次写入一个比整份字节预算还大一字节的值，
/// 它必须返回 `ValueTooLarge` 且读不到。超大值是同一个共享 `Arc`，本身不产生内存增长。
async fn once(
    cache: &Cache,
    turn: u64,
    small: &CacheValue,
    huge: &CacheValue,
) -> Result<Outcome, String> {
    if turn.is_multiple_of(16) {
        let key = format!("huge-{turn}");
        if cache.insert(key.as_str(), huge.clone()).await != Err(CacheError::ValueTooLarge) {
            return Err("a value above the byte budget was accepted".into());
        }
        return match cache.get(&key).await.map_err(|error| error.to_string())? {
            None => Ok(Outcome::Rejected),
            Some(_) => Err("a value above the byte budget was kept".into()),
        };
    }
    cache
        .insert(format!("entry-{turn}"), small.clone())
        .await
        .map_err(|error| error.to_string())?;
    Ok(Outcome::Accepted)
}

async fn usage(cache: &Cache) -> Result<CacheUsage, String> {
    let usage = cache
        .memory_usage()
        .await
        .ok_or("the cache is not process-local")?;
    if usage.entries > ENTRIES || usage.weighted_bytes > CAPACITY_BYTES {
        return Err(format!(
            "cache held {} entries weighing {} bytes",
            usage.entries, usage.weighted_bytes
        ));
    }
    Ok(usage)
}

pub(crate) async fn local_cache(window: Duration) -> Result<Report, String> {
    let loader = config(&[
        ("cache.max_capacity_bytes", json!(CAPACITY_BYTES)),
        ("cache.max_entries", json!(ENTRIES)),
    ])?;
    let running = App::new()
        .config(loader)
        .plugin(CachePlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let cache = running
        .state::<Cache>()
        .ok_or_else(|| "Cache missing from the assembly".to_string())?;
    let small: CacheValue = Arc::from(vec![7_u8; VALUE_BYTES]);
    let huge: CacheValue = Arc::from(vec![7_u8; CAPACITY_BYTES as usize + 1]);
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let cache = cache.clone();
        move || -> LoadFuture {
            let (cache, small, huge) = (cache.clone(), small.clone(), huge.clone());
            let turn = turn.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { once(&cache, turn, &small, &huge).await })
        }
    };
    let probe = {
        let cache = cache.clone();
        async move {
            if usage(&cache).await?.entries < ENTRIES / 2 {
                return Err("the saturated cache never approached its entry limit".into());
            }
            let key = "recovered";
            let value: CacheValue = Arc::from(&b"value"[..]);
            let failed = |error: CacheError| error.to_string();
            // 满载时 TinyLFU 只接纳访问频率高于淘汰候选的新 key，先用几次未命中读抬高它的频率。
            for _ in 0..8 {
                cache.get(key).await.map_err(failed)?;
            }
            usage(&cache).await?;
            cache.insert(key, value.clone()).await.map_err(failed)?;
            usage(&cache).await?;
            match cache.get(key).await.map_err(failed)? {
                Some(found) if Arc::ptr_eq(&found, &value) => usage(&cache).await.map(drop),
                _ => Err("a small entry was not kept after the load".into()),
            }
        }
    };
    // 常规写入是一次 moka insert；超大值在写入前按字节预算拒绝，不进 moka。
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
