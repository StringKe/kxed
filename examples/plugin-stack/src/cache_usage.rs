//! `Cache` 原语的两种常见写法：按用户的固定窗口限额，与读穿缓存一个 JSON 结构。

use kxed::prelude::*;
use kxed_plugin_cache::{Cache, CacheError};
use std::future::Future;
use std::time::Duration;

const QUOTA_WINDOW: Duration = Duration::from_secs(60);
const PLAN_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub name: String,
    pub seats: u32,
}

/// 每个用户每个窗口至多 `limit` 次。`Indeterminate`（504）时计数可能已经加上，handler 原样返回，不自动重发。
pub async fn take_quota(cache: &Cache, user: &str, limit: i64) -> Result<bool, CacheError> {
    let used = cache
        .increment(format!("quota:{user}"), 1, QUOTA_WINDOW)
        .await?;
    Ok(used <= limit)
}

/// 命中时直接解码返回；Redis 不可用时返回 `load` 刚算出的值，读请求不因缓存故障失败。
pub async fn plan<F, Fut>(cache: &Cache, account: &str, load: F) -> Result<Plan, AppErr>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Plan, AppErr>>,
{
    cache
        .get_or_compute_json(format!("plan:{account}"), PLAN_TTL, load)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn running() -> kxed::Running {
        let mut loader = ConfigLoader::new()
            .root(env!("CARGO_MANIFEST_DIR"))
            .environment("test")
            .unwrap()
            .read_dotenv(false)
            .read_process_environment(false);
        for key in [
            "server.http.bind",
            "server.tcp.bind",
            "server.udp.bind",
            "fabric.cluster.bind",
            "fabric.gossip.bind",
        ] {
            loader = loader.with_override(key, "127.0.0.1:0").unwrap();
        }
        let repository = loader
            .with_override("tasks.storage.url", "sqlite::memory:")
            .unwrap()
            .load()
            .unwrap();
        crate::build_app(RuntimeConfig::from_repository(repository).unwrap())
            .unwrap()
            .start()
            .await
            .unwrap()
    }

    #[test]
    fn quota_and_read_through_plan_use_the_shared_cache_handle() {
        kxed::tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let running = running().await;
                let cache = running.state::<Cache>().unwrap();
                assert!(take_quota(&cache, "alice", 2).await.unwrap());
                assert!(take_quota(&cache, "alice", 2).await.unwrap());
                assert!(!take_quota(&cache, "alice", 2).await.unwrap());
                assert!(take_quota(&cache, "bob", 2).await.unwrap());

                let loads = &AtomicUsize::new(0);
                let load = move || async move {
                    loads.fetch_add(1, Ordering::SeqCst);
                    Ok(Plan {
                        name: "team".to_owned(),
                        seats: 5,
                    })
                };
                let first = plan(&cache, "acme", load).await.unwrap();
                let second = plan(&cache, "acme", load).await.unwrap();
                assert_eq!((first.seats, &second), (5, &first));
                assert_eq!(loads.load(Ordering::SeqCst), 1);
                running.shutdown().await.unwrap();
            });
    }
}
