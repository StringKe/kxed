use super::support::{config, payload, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::cache::{Cache, CacheKey, CachePlugin, CacheValue};
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const VALUE_BYTES: usize = 64;
const MOKA_ENTRIES: u64 = 65_536;
const MAINTENANCE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(300);

type MokaCache = moka::future::Cache<CacheKey, CacheValue>;

/// kxed 模式取 `CachePlugin` 装配出的 `Cache`（带 weigher、TTL、key 校验与周期维护）；moka 模式是按条目数限容的裸 moka 加同样的周期维护，两者差值就是插件句柄与配置带来的开销。
#[derive(Clone)]
enum Store {
    Kxed(Arc<Cache>),
    Moka(Arc<MokaCache>),
}

impl Store {
    async fn set_get(
        &self,
        key: &CacheKey,
        value: CacheValue,
    ) -> Result<Option<CacheValue>, String> {
        match self {
            Self::Kxed(cache) => {
                cache.insert(key.clone(), value).await.map_err(text)?;
                cache.get(key).await.map_err(text)
            }
            Self::Moka(cache) => {
                cache.insert(key.clone(), value).await;
                Ok(cache.get(key).await)
            }
        }
    }
}

pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (store, stop): (Store, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .config(config(&[])?)
                .plugin(CachePlugin::new())
                .start()
                .await
                .map_err(text)?;
            let Some(cache) = running.state::<Cache>() else {
                let _ = running.shutdown().await;
                return Err("Cache missing from the assembly".into());
            };
            (
                Store::Kxed(cache),
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "moka" => {
            let cache = Arc::new(MokaCache::new(MOKA_ENTRIES));
            let maintenance = tokio::spawn(maintain(cache.clone()));
            (
                Store::Moka(cache),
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
            let store = store.clone();
            let key: CacheKey = Arc::from(format!(
                "surface-{}",
                serial.fetch_add(1, Ordering::Relaxed)
            ));
            Box::pin(async move {
                Ok(Box::new(SetGet {
                    store,
                    key,
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

/// 与 `CachePlugin` 相同的周期维护：moka 0.12 没有后台线程，裸用时 insert 可能永久停在写日志就绪事件上。
async fn maintain(cache: Arc<MokaCache>) {
    let mut tick = tokio::time::interval(MAINTENANCE_INTERVAL);
    loop {
        tick.tick().await;
        cache.run_pending_tasks().await;
    }
}

struct SetGet {
    store: Store,
    key: CacheKey,
    sequence: u64,
}

impl Client for SetGet {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let value: CacheValue = Arc::from(payload(self.sequence, VALUE_BYTES));
            let found =
                tokio::time::timeout(IO_LIMIT, self.store.set_get(&self.key, value.clone()))
                    .await
                    .map_err(|_| "cache set/get timed out".to_string())??;
            // 值内嵌递增序号：读回低序号或跨 key 载荷均表明写入未按当前 key 生效。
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
