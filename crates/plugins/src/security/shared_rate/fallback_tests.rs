use super::*;
use crate::redis::fred::prelude::{ClientLike, Config as FredConfig, Pool as FredPool};
use crate::security::config::SecurityConfig;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::ConfigLoader;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tower::ServiceExt;

const SHORT_CIRCUIT_SINGLE_BOUND: Duration = Duration::from_millis(25);
const SHORT_CIRCUIT_BURST_BOUND: Duration = Duration::from_millis(35);
const PROBE_INTERVAL: Duration = Duration::from_millis(80);
const PROBE_SETTLE_MARGIN: Duration = Duration::from_millis(20);
const CIRCUIT_PROBE_WINDOW: Duration = Duration::from_millis(60);
const CIRCUIT_PROBE_SLEEP: Duration = Duration::from_millis(70);

struct MockRateRedis {
    url: String,
    frozen: Arc<AtomicBool>,
    unfreeze: Arc<watch::Sender<bool>>,
    task: JoinHandle<()>,
}

impl MockRateRedis {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let frozen = Arc::new(AtomicBool::new(false));
        let (unfreeze_tx, _) = watch::channel(false);
        let unfreeze = Arc::new(unfreeze_tx);
        let counts: Arc<Mutex<HashMap<String, u32>>> = Arc::new(Mutex::new(HashMap::new()));
        let f = Arc::clone(&frozen);
        let u = Arc::clone(&unfreeze);
        let c = Arc::clone(&counts);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let f = Arc::clone(&f);
                let mut rx = u.subscribe();
                let c = Arc::clone(&c);
                tokio::spawn(async move {
                    serve_conn(stream, f, &mut rx, c).await;
                });
            }
        });
        Self {
            url,
            frozen,
            unfreeze,
            task,
        }
    }

    fn set_frozen(&self, freeze: bool) {
        self.frozen.store(freeze, Ordering::Release);
        self.unfreeze.send_replace(freeze);
    }

    async fn connect_pool(&self) -> RedisPool {
        let config = FredConfig::from_url(&self.url).unwrap();
        let pool = FredPool::new(config, None, None, None, 1).unwrap();
        pool.init().await.unwrap();
        pool
    }
}

impl Drop for MockRateRedis {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve_conn(
    stream: tokio::net::TcpStream,
    frozen: Arc<AtomicBool>,
    gate: &mut watch::Receiver<bool>,
    counts: Arc<Mutex<HashMap<String, u32>>>,
) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    while let Some(parts) = read_resp(&mut reader).await {
        let cmd = parts[0].to_ascii_uppercase();
        if matches!(cmd.as_str(), "EVAL" | "EVALSHA") && frozen.load(Ordering::Acquire) {
            if gate.wait_for(|is_frozen| !*is_frozen).await.is_err() {
                break;
            }
        }
        let reply: Vec<u8> = match cmd.as_str() {
            "PING" => b"+PONG\r\n".to_vec(),
            "QUIT" => {
                let _ = write.write_all(b"+OK\r\n").await;
                break;
            }
            "HELLO" => b"-ERR unknown command 'HELLO'\r\n".to_vec(),
            "INFO" => b"$13\r\nrole:master\r\n\r\n".to_vec(),
            "EVAL" | "EVALSHA" => {
                let numkeys: usize = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);
                let key = parts.get(3).cloned().unwrap_or_default();
                let burst: u32 = parts
                    .get(3 + numkeys + 1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(2);
                let mut map = counts.lock().unwrap();
                let used = map.entry(key).or_insert(0);
                if *used < burst {
                    *used += 1;
                    b":0\r\n".to_vec()
                } else {
                    b":1000000\r\n".to_vec()
                }
            }
            _ => b"+OK\r\n".to_vec(),
        };
        if write.write_all(&reply).await.is_err() {
            break;
        }
    }
}

async fn read_resp(reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Option<Vec<String>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let count: usize = line.trim_end().strip_prefix('*')?.parse().ok()?;
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        line.clear();
        if reader.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let len: usize = line.trim_end().strip_prefix('$')?.parse().ok()?;
        let mut buf = vec![0_u8; len + 2];
        reader.read_exact(&mut buf).await.ok()?;
        buf.truncate(len);
        parts.push(String::from_utf8(buf).ok()?);
    }
    Some(parts)
}

fn build_app(limits: Arc<SharedLimits>) -> Router {
    Router::new()
        .route("/", get(|| async { "ok" }))
        .route("/strict", get(|| async { "strict" }))
        .layer(axum::middleware::from_fn(
            move |req: Request<Body>, next: Next| guard(Arc::clone(&limits), req, next),
        ))
}

async fn call(app: &Router, path: &str, peer: [u8; 4]) -> StatusCode {
    let mut req = Request::get(path).body(Body::empty()).unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(std::net::SocketAddr::from((peer, 40_000))));
    app.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fallback_local_limits_reject_route_short_circuits_and_recovers_shared_counting() {
    let server = MockRateRedis::start().await;
    let pool_a = server.connect_pool().await;
    let pool_b = server.connect_pool().await;

    let repo = ConfigLoader::testing()
        .with_override("security.rate_limit.backend", "redis")
        .unwrap()
        .with_override("security.rate_limit.requests_per_second", 1)
        .unwrap()
        .with_override("security.rate_limit.burst", 2)
        .unwrap()
        .with_override("security.rate_limit.backend_timeout", "40ms")
        .unwrap()
        .with_override(
            "security.rate_limit.routes",
            json!([{
                "path_prefix": "/strict",
                "requests_per_second": 1,
                "burst": 5,
                "on_backend_failure": "reject"
            }]),
        )
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<SecurityConfig>().unwrap();
    assert_eq!(
        cfg.rate_limit.on_backend_failure,
        RateLimitFailurePolicy::Local
    );
    assert_eq!(
        cfg.rate_limit.routes[0].on_backend_failure,
        Some(RateLimitFailurePolicy::Reject)
    );

    let metrics_a = SecurityMetrics::default();
    let metrics_b = SecurityMetrics::default();
    let key = ClientKey::new(&cfg.trusted_proxy, None);
    let limits_a = SharedLimits::with_circuit(
        pool_a,
        "test:rate:".to_owned(),
        &cfg.rate_limit,
        key.clone(),
        metrics_a.clone(),
        3,
        PROBE_INTERVAL,
    );
    let limits_b = SharedLimits::with_circuit(
        pool_b,
        "test:rate:".to_owned(),
        &cfg.rate_limit,
        key,
        metrics_b.clone(),
        3,
        PROBE_INTERVAL,
    );
    let app_a = build_app(limits_a);
    let app_b = build_app(limits_b);

    // 1. 冻结 Redis：普通路由按默认 local 放行 200 且仍受本机 burst=2 限流 429；reject 路由返回 503。
    server.set_frozen(true);
    assert_eq!(call(&app_a, "/", [10, 9, 0, 1]).await, StatusCode::OK);
    assert_eq!(call(&app_a, "/", [10, 9, 0, 1]).await, StatusCode::OK);
    assert_eq!(
        call(&app_a, "/", [10, 9, 0, 1]).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // 连续 3 次超时已打开熔断，此时对 /strict 的 reject 路由立即 503，不再等待 40ms。
    let strict_started = Instant::now();
    assert_eq!(
        call(&app_a, "/strict", [10, 9, 0, 2]).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        strict_started.elapsed() < SHORT_CIRCUIT_SINGLE_BOUND,
        "reject route must short-circuit when circuit is open: {:?}",
        strict_started.elapsed()
    );

    // 指标区分三类结果：退回本地、被限流 429、后端被拒 503。
    assert_eq!(metrics_a.rate_backend_fallback_total(), 3);
    assert_eq!(metrics_a.reject_total(SecurityRejectReason::RateLimit), 1);
    assert_eq!(metrics_a.reject_total(SecurityRejectReason::RateBackend), 1);
    let rendered = metrics_a.render_metrics();
    assert!(
        rendered.contains("kxed_security_rate_backend_fallback_total 3\n"),
        "{rendered}"
    );

    // 熔断窗口内连续 10 次请求不会叠加 10 * 40ms 超时。
    let burst_started = Instant::now();
    for last in 10..20_u8 {
        assert_eq!(call(&app_a, "/", [10, 9, 1, last]).await, StatusCode::OK);
    }
    assert!(
        burst_started.elapsed() < SHORT_CIRCUIT_BURST_BOUND,
        "short-circuited local fallback must not stack backend_timeout: {:?}",
        burst_started.elapsed()
    );

    // 2. Redis 恢复并超过试探间隔：单飞试探成功后关闭熔断，两实例重新共享同一个 Redis 计数。
    server.set_frozen(false);
    tokio::time::sleep(PROBE_INTERVAL + PROBE_SETTLE_MARGIN).await;

    let shared_ip = [10, 9, 2, 1];
    assert_eq!(call(&app_a, "/", shared_ip).await, StatusCode::OK);
    assert_eq!(call(&app_a, "/", shared_ip).await, StatusCode::OK);
    assert_eq!(
        call(&app_b, "/", shared_ip).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(metrics_b.rate_backend_fallback_total(), 0);
}

fn load_app(slug: Option<&str>) -> Arc<kxed_core::crypto::AppConfig> {
    let mut loader = ConfigLoader::testing();
    if let Some(slug) = slug {
        loader = loader.with_override("app.slug", slug).unwrap();
    }
    loader
        .load()
        .unwrap()
        .config::<kxed_core::crypto::AppConfig>()
        .unwrap()
}

#[test]
fn rate_key_prefix_defaults_without_slug_and_isolates_by_app_slug() {
    let default_prefix = rate_key_prefix(&load_app(None));
    assert_eq!(default_prefix, "kxed:security:rate:");
    assert_eq!(
        rate_key(&default_prefix, "127.0.0.1", GLOBAL_SCOPE),
        "kxed:security:rate:{127.0.0.1}:*"
    );

    let alpha_prefix = rate_key_prefix(&load_app(Some("alpha_app")));
    let beta_prefix = rate_key_prefix(&load_app(Some("beta_app")));
    assert_eq!(alpha_prefix, "alpha_app:security:rate:");
    assert_eq!(beta_prefix, "beta_app:security:rate:");
    assert_ne!(
        rate_key(&alpha_prefix, "127.0.0.1", GLOBAL_SCOPE),
        rate_key(&beta_prefix, "127.0.0.1", GLOBAL_SCOPE)
    );
}

#[test]
fn rate_key_escapes_prefix_and_client_to_keep_tiers_in_same_slot() {
    use crate::redis::fred::util::redis_keyslot;

    fn first_hash_tag(key: &str) -> Option<&str> {
        let start = key.find('{')? + 1;
        let end = key[start..].find('}')?;
        (end > 0).then_some(&key[start..start + end])
    }

    let prefixes = [
        "kxed:security:rate:",
        "{tenant}:security:rate:",
        "unclosed{rate:",
        "p%7B1%7D:rate:",
    ];
    let clients = [
        "127.0.0.1",
        "2001:db8::1",
        "key:0123456789abcdef",
        "raw{client}tag%25",
        "",
    ];
    for prefix in prefixes {
        for client in clients {
            let global = rate_key(prefix, client, GLOBAL_SCOPE);
            let route = rate_key(prefix, client, "/login");
            let expected_tag = if client.is_empty() {
                "unknown".to_owned()
            } else {
                escape_hash_tag(client)
            };
            assert_eq!(first_hash_tag(&global), Some(expected_tag.as_str()));
            assert_eq!(first_hash_tag(&route), Some(expected_tag.as_str()));
            assert_eq!(
                redis_keyslot(global.as_bytes()),
                redis_keyslot(route.as_bytes()),
                "prefix={prefix:?} client={client:?}"
            );
        }
        let key_a = rate_key(prefix, "10.0.0.1", GLOBAL_SCOPE);
        let key_b = rate_key(prefix, "10.0.0.2", GLOBAL_SCOPE);
        assert_ne!(
            first_hash_tag(&key_a),
            first_hash_tag(&key_b),
            "prefix `{prefix}` must not hijack client tags"
        );
    }
}

#[tokio::test]
async fn circuit_opens_after_threshold_short_circuits_and_probes_single_flight() {
    let circuit = BackendCircuit::new(3, CIRCUIT_PROBE_WINDOW);
    assert!(!circuit.is_degraded());
    assert!(matches!(circuit.begin_attempt(), BackendAttempt::Normal));
    circuit.record_failure("timeout", RateLimitFailurePolicy::Local);
    circuit.record_failure("timeout", RateLimitFailurePolicy::Local);
    assert!(!circuit.is_degraded());
    circuit.record_failure("timeout", RateLimitFailurePolicy::Local);
    assert!(circuit.is_degraded());
    assert!(matches!(
        circuit.begin_attempt(),
        BackendAttempt::SkipDegraded
    ));

    tokio::time::sleep(CIRCUIT_PROBE_SLEEP).await;
    let probe = circuit.begin_attempt();
    assert!(matches!(probe, BackendAttempt::Probe(_)));
    assert!(matches!(
        circuit.begin_attempt(),
        BackendAttempt::SkipDegraded
    ));
    drop(probe);

    circuit.record_success();
    assert!(!circuit.is_degraded());
    assert!(matches!(circuit.begin_attempt(), BackendAttempt::Normal));
}
