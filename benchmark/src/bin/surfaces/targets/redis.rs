use super::support::{config_values, payload, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::redis::fred::clients::Client as RedisClient;
use kxed::plugins::redis::fred::prelude::{
    Builder, ClientLike, Config, Error, ErrorKind, KeysInterface, ReconnectPolicy, Value,
};
use kxed::plugins::redis::{RedisPlugin, RedisPool};
use kxed::serde_json::json;
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const URL_ENV: &str = "KXED_SURFACES_REDIS_URL";
const POOL_SIZE: usize = 16;
const VALUE_BYTES: usize = 64;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
// WHY: 与 RedisConfig::defaults() 的其余字段一致，让 fred 对照组只在生命周期管理上与插件不同。
const CONNECTION_TIMEOUT_MS: u64 = 5_000;
const COMMAND_TIMEOUT_MS: u64 = 5_000;
const MAX_COMMAND_BUFFER_LEN: usize = 10_000;
const RECONNECT_MAX_ATTEMPTS: u32 = 0;
const RECONNECT_MIN_DELAY_MS: u32 = 100;
const RECONNECT_MAX_DELAY_MS: u32 = 30_000;
const RECONNECT_BACKOFF_BASE: u32 = 2;

/// kxed 模式经 redis plugin 装配出的 RedisPool 取连接；fred 模式用同样连接设置直接建对照 Pool。
/// 两者是同一个 `fred::clients::Pool` 类型，call 侧逻辑完全共用。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let url = std::env::var(URL_ENV).map_err(|_| format!("{URL_ENV} is not set"))?;
    let (pool, teardown): (Arc<RedisPool>, StopFuture) = match mode.as_str() {
        "kxed" => {
            let loader = config_values(&[
                ("redis.url", json!(url)),
                ("redis.pool_size", json!(POOL_SIZE)),
            ])?;
            let running = App::new()
                .config(loader)
                .plugin(RedisPlugin::new())
                .start()
                .await
                .map_err(text)?;
            let Some(pool) = running.state::<RedisPool>() else {
                let _ = running.shutdown().await;
                return Err("RedisPool missing from the assembly".into());
            };
            (
                pool,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "fred" => {
            let mut config =
                Config::from_url(&url).map_err(|error| format!("invalid {URL_ENV}: {error}"))?;
            config.fail_fast = true;
            let mut builder = Builder::from_config(config);
            builder
                .with_connection_config(|connection| {
                    connection.connection_timeout = Duration::from_millis(CONNECTION_TIMEOUT_MS);
                    connection.internal_command_timeout = Duration::from_millis(COMMAND_TIMEOUT_MS);
                    connection.max_command_buffer_len = MAX_COMMAND_BUFFER_LEN;
                    connection.tcp.nodelay = Some(true);
                })
                .with_performance_config(|performance| {
                    performance.default_command_timeout = Duration::from_millis(COMMAND_TIMEOUT_MS);
                })
                .set_policy(ReconnectPolicy::new_exponential(
                    RECONNECT_MAX_ATTEMPTS,
                    RECONNECT_MIN_DELAY_MS,
                    RECONNECT_MAX_DELAY_MS,
                    RECONNECT_BACKOFF_BASE,
                ));
            let pool = builder.build_pool(POOL_SIZE).map_err(text)?;
            let tasks = pool.connect_pool();
            tokio::time::timeout(STARTUP_TIMEOUT, pool.wait_for_connect())
                .await
                .map_err(|_| "fred pool startup timed out".to_string())?
                .map_err(text)?;
            let pool = Arc::new(pool);
            let teardown_pool = pool.clone();
            (
                pool,
                Box::pin(async move {
                    let quit = teardown_pool.quit().await;
                    for task in tasks {
                        task.abort();
                    }
                    quit.map_err(text)
                }),
            )
        }
        other => return Err(format!("S18 has no mode {other}")),
    };
    let prefix = Uuid::new_v4();
    let counter = Arc::new(AtomicU64::new(0));
    let cleanup_pool = pool.clone();
    let created = counter.clone();
    let stop: StopFuture = Box::pin(async move {
        let count = created.load(Ordering::Relaxed);
        if count > 0 {
            let keys: Vec<String> = (0..count).map(|index| key_for(prefix, index)).collect();
            let _: Result<i64, Error> = cleanup_pool.next().del(keys).await;
        }
        teardown.await
    });
    Ok(Target::new(
        move || {
            let pool = pool.clone();
            let counter = counter.clone();
            Box::pin(async move {
                let index = counter.fetch_add(1, Ordering::Relaxed);
                let client = pool.next().clone();
                Ok(Box::new(RedisRoundTrip {
                    client,
                    key: key_for(prefix, index),
                    sequence: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

fn key_for(prefix: Uuid, index: u64) -> String {
    format!("kxed:surfaces:s18:{prefix}:{index}")
}

struct RedisRoundTrip {
    client: RedisClient,
    key: String,
    sequence: u64,
}

impl Client for RedisRoundTrip {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let bytes = payload(self.sequence, VALUE_BYTES);
            let exchange = async {
                self.client
                    .set::<(), _, _>(
                        self.key.as_str(),
                        Value::Bytes(bytes.clone().into()),
                        None,
                        None,
                        false,
                    )
                    .await?;
                self.client
                    .get::<Option<Vec<u8>>, _>(self.key.as_str())
                    .await
            };
            let outcome = tokio::time::timeout(IO_LIMIT, exchange)
                .await
                .map_err(|_| "redis SET/GET timed out".to_string())?;
            match outcome {
                Ok(read) if read.as_deref() == Some(bytes.as_slice()) => Ok(Outcome::Accepted),
                Ok(read) => Err(format!("GET returned {read:?} for {}", self.key)),
                Err(error) if *error.kind() == ErrorKind::Backpressure => Ok(Outcome::Rejected),
                Err(error) => Err(format!("SET/GET {}: {error}", self.key)),
            }
        })
    }
}
