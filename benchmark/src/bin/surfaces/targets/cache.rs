use super::support::{payload, runtime_config, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::plugins::cache::{moka, CacheKey, CachePlugin, CacheValue, LocalCache};
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const VALUE_BYTES: usize = 64;
const MOKA_ENTRIES: u64 = 65_536;
const MAINTENANCE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(300);

/// kxed 模式取 `CachePlugin` 装配出的 `LocalCache`（带 weigher、TTL 与周期维护）；moka 模式是同一 crate 按条目数限容的裸 cache
/// 加同样的周期维护，两者差值就是插件配置带来的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (cache, stop): (Arc<LocalCache>, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .plugin(CachePlugin::new())
                .start()
                .await
                .map_err(text)?;
            let Some(cache) = running.state::<LocalCache>() else {
                let _ = running.shutdown().await;
                return Err("LocalCache missing from the assembly".into());
            };
            (
                cache,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "moka" => {
            let cache = Arc::new(moka::future::Cache::new(MOKA_ENTRIES));
            let maintenance = tokio::spawn(maintain(cache.clone()));
            (
                cache,
                Box::pin(async move {
                    maintenance.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S17 has no mode {other}")),
    };
    let serial = Arc::new(AtomicU64::new(0));
    Ok(Target::new(
        move || {
            let cache = cache.clone();
            let key: CacheKey = Arc::from(format!(
                "surface-{}",
                serial.fetch_add(1, Ordering::Relaxed)
            ));
            Box::pin(async move {
                Ok(Box::new(SetGet {
                    cache,
                    key,
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

/// 与 `CachePlugin` 相同的周期维护：moka 0.12 没有后台线程，裸用时 insert 可能永久停在写日志就绪事件上。
async fn maintain(cache: Arc<LocalCache>) {
    let mut tick = tokio::time::interval(MAINTENANCE_INTERVAL);
    loop {
        tick.tick().await;
        cache.run_pending_tasks().await;
    }
}

struct SetGet {
    cache: Arc<LocalCache>,
    key: CacheKey,
    sequence: u64,
}

impl Client for SetGet {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let value: CacheValue = Arc::from(payload(self.sequence, VALUE_BYTES));
            let exchange = async {
                self.cache.insert(self.key.clone(), value.clone()).await;
                self.cache.get(&self.key).await
            };
            let found = tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "cache set/get timed out".to_string())?;
            // 值带序号：读到上一轮的值或别人的值都说明写入没有按 key 生效。
            match found {
                Some(found) if found[..] == value[..] => Ok(Outcome::Accepted),
                Some(_) => Err(format!(
                    "cache {} returned a stale value at {}",
                    self.key, self.sequence
                )),
                None => Err(format!(
                    "cache {} lost a fresh value at {}",
                    self.key, self.sequence
                )),
            }
        })
    }
}
