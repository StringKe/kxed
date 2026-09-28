use super::proxy::PausableProxy;
use super::repository;
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugin::PluginManager;
use kxed::plugins::redis::fred::prelude::{Client, Error, ErrorKind, KeysInterface, Value};
use kxed::plugins::redis::{RedisPlugin, RedisPool};
use kxed::serde_json::json;
use std::time::Duration;

const URL_ENV: &str = "KXED_SATURATE_REDIS_URL";
const POOL: usize = 256;
/// 256 条连接乘以每条 4096 恰好等于 1048576 的合计 command buffer 上限。
const BUFFER: usize = 4_096;
const KEY: &str = "kxed:saturate:l37";
const VALUE_BYTES: usize = 1024;
const PAUSE: Duration = Duration::from_millis(150);
const REJECT_BACKOFF: Duration = Duration::from_millis(10);

/// 把 URL 的 host:port 换成代理地址，返回改写后的 URL 与原上游地址；只接受单节点明文 URL。
fn through_proxy(url: &str, proxy: std::net::SocketAddr) -> Result<(String, String), String> {
    let invalid = || format!("{URL_ENV} must be a single-node redis:// or valkey:// URL");
    let (scheme, rest) = url.split_once("://").ok_or_else(invalid)?;
    if scheme != "redis" && scheme != "valkey" {
        return Err(invalid());
    }
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (credentials, host) = match authority.rsplit_once('@') {
        Some((credentials, host)) => (format!("{credentials}@"), host),
        None => (String::new(), authority),
    };
    if host.is_empty() {
        return Err(invalid());
    }
    let upstream = if host.contains(':') {
        host.to_owned()
    } else {
        format!("{host}:6379")
    };
    Ok((format!("{scheme}://{credentials}{proxy}{path}"), upstream))
}

fn set_outcome(result: Result<(), Error>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(error) if *error.kind() == ErrorKind::Backpressure => Ok(Outcome::Rejected),
        Err(error) => Err(format!("SET: {error}")),
    }
}

async fn set(client: &Client, value: &Value) -> Result<Outcome, String> {
    let result = client
        .set::<(), _, _>(KEY, value.clone(), None, None, false)
        .await;
    let outcome = set_outcome(result);
    // Backpressure 是同步立即返回；8192 个调用方只 yield 会占满 runtime，饿死 router 写出，
    // 被接纳的命令反而撞上 command timeout。被拒后退避是真实客户端的行为。
    if matches!(outcome, Ok(Outcome::Rejected)) {
        tokio::time::sleep(REJECT_BACKOFF).await;
    }
    outcome
}

/// 负载只打第一条连接：代理周期性停读后，它的 socket 写满、router 停在写入上，
/// 8192 个并发调用方很快填满 4096 深的 command buffer，其余立即 `Backpressure`。
pub(crate) async fn command_buffer(window: Duration) -> Result<Report, String> {
    let url = std::env::var(URL_ENV).map_err(|_| format!("{URL_ENV} unset"))?;
    let placeholder = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
    let (_, upstream) = through_proxy(&url, placeholder)?;
    let mut proxy = PausableProxy::start(upstream).await?;
    let (proxied, _) = through_proxy(&url, proxy.addr)?;
    let repository = repository(&[
        ("redis.url", json!(proxied)),
        ("redis.pool_size", json!(POOL)),
        ("redis.max_command_buffer_len", json!(BUFFER)),
    ])?;
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(repository)
        .map_err(|error| error.to_string())?;
    manager
        .register(RedisPlugin::new())
        .map_err(|error| error.to_string())?;
    manager.boot().await.map_err(|error| error.to_string())?;
    let pool = manager
        .app_state()
        .require::<RedisPool>()
        .map_err(|error| error.to_string())?;
    let target = pool
        .clients()
        .first()
        .cloned()
        .ok_or_else(|| "the Redis pool has no clients".to_string())?;
    let value = Value::Bytes(vec![b'v'; VALUE_BYTES].into());
    proxy.cycle(PAUSE);
    let load = {
        let (target, value) = (target.clone(), value.clone());
        move || -> LoadFuture {
            let (target, value) = (target.clone(), value.clone());
            Box::pin(async move { set(&target, &value).await })
        }
    };
    let probe = {
        let pool = pool.clone();
        let proxy = &proxy;
        async move {
            proxy.resume_for_good();
            for client in [&target, pool.next()] {
                client
                    .set::<(), _, _>(KEY, "recovered", None, None, false)
                    .await
                    .map_err(|error| format!("recovered SET: {error}"))?;
                let read: Option<String> = client
                    .get(KEY)
                    .await
                    .map_err(|error| format!("recovered GET: {error}"))?;
                if read.as_deref() != Some("recovered") {
                    return Err(format!("recovered GET returned {read:?}"));
                }
            }
            Ok(())
        }
    };
    // 被接纳的 SET 排在 4096 条积压之后经半占空比代理写出，合同是在 command timeout（默认 5s）内完成；
    // 拒绝是入队时立即返回。
    let plan = Plan {
        concurrency: 8_192,
        p99_limit: Duration::from_millis(5_000),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    let _: Result<i64, _> = pool.next().del(KEY).await;
    let shutdown = manager.shutdown().await.map_err(|error| error.to_string());
    drop(proxy);
    let report = report?;
    shutdown.map(|()| report)
}
