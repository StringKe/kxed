//! 计数服务器的墙钟跳变：GCRA 的理论到达时刻按 Redis `TIME` 计算，前跳不锁 key，后跳最多锁一个发放间隔。

use super::unique;
use crate::tests::support::from_peer;
use crate::{RateLimitError, RateLimiter, RateQuota, SecurityPlugin};
use axum::body::Body;
use axum::http::header::RETRY_AFTER;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness, EVENT_LIMIT};
use kxed_plugin_redis::RedisPlugin;
use serde_json::json;
use std::net::Ipv4Addr;
use std::process::Command;
use std::time::{Duration, Instant};
use tower::ServiceExt;

/// 每 20 秒发放一次、burst 3：一个发放间隔远短于下面的跳变幅度。
static QUOTA: RateQuota = RateQuota::per_minute("clock-jump", 3, 3);
const EMISSION: Duration = Duration::from_secs(20);
const JUMP_SECS: i64 = 3_600;
const PEER: Ipv4Addr = Ipv4Addr::new(10, 9, 0, 1);

/// 专用容器经 libfaketime 读偏移文件，运行中改偏移就是服务器墙钟跳变；monotonic 时钟不受影响。
struct FakeClockServer {
    name: String,
    url: String,
}

/// 轮次连 Valkey（`valkey://`）时起 Valkey 的 faketime 镜像，否则起 Redis 的，证明的是轮次所测的那种服务器。
fn faketime_image() -> (String, &'static str) {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .expect("KXED_TEST_REDIS_URL must select the shared Redis or Valkey of the round");
    let (variable, scheme) = if url.starts_with("valkey") {
        ("KXED_TEST_VALKEY_FAKETIME_IMAGE", "valkey")
    } else {
        ("KXED_TEST_REDIS_FAKETIME_IMAGE", "redis")
    };
    let image = std::env::var(variable).unwrap_or_else(|_| {
        panic!("{variable} must name the image built by `docker compose --profile tools build`")
    });
    (image, scheme)
}

impl FakeClockServer {
    /// 官方镜像的 entrypoint 把 `-` 开头的参数交给自带的 redis-server 或 valkey-server。
    fn start(image: &str, scheme: &str) -> Self {
        let name = format!(
            "kxed-security-faketime-{}",
            unique("server").replace('-', "")
        );
        let run = [
            "run",
            "-d",
            "--pull",
            "never",
            "--name",
            &name,
            "-p",
            "127.0.0.1::6379",
            image,
            "--save",
            "",
            "--appendonly",
            "no",
            "--protected-mode",
            "no",
        ];
        docker(&run);
        let mut server = Self {
            url: String::new(),
            name,
        };
        let address = docker(&["port", &server.name, "6379/tcp"]);
        let address = address.lines().next().expect("published port").trim();
        let started = Instant::now();
        while !answers_ping(&server.name) {
            assert!(
                started.elapsed() < EVENT_LIMIT,
                "{} never answered PING",
                server.name
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        server.url = format!("{scheme}://{address}/0");
        server
    }

    /// 先写临时文件再 rename：libfaketime 每次取时间都重读偏移文件，读到截断后的空文件会让服务器进程退出。
    fn jump_to(&self, offset_secs: i64) {
        let line = format!("echo {offset_secs:+} > /var/lib/faketime/offset.next && mv /var/lib/faketime/offset.next /var/lib/faketime/offset");
        docker(&["exec", &self.name, "sh", "-c", &line]);
    }
}

impl Drop for FakeClockServer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .output();
    }
}

fn answers_ping(name: &str) -> bool {
    Command::new("docker")
        .args([
            "exec",
            name,
            "sh",
            "-c",
            "$(command -v valkey-cli || command -v redis-cli) ping",
        ])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"PONG"))
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

async fn process(url: &str) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("redis.url", url)
        .config_override("security.rate_limit.backend", "redis")
        .config_override("security.rate_limit.requests_per_second", 1_000)
        .config_override("security.rate_limit.burst", 1_000)
        .config_override(
            "security.rate_limit.routes",
            json!([{"path_prefix": "/tight", "requests_per_second": 1, "burst": 1}]),
        )
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .boot_http(Router::new().route("/tight", get(|| async { "ok" })), None)
        .await
        .unwrap()
}

async fn tight(running: &RunningPluginHarness) -> (StatusCode, Option<u64>) {
    let request = Request::get("/tight").body(Body::empty()).unwrap();
    let response = running
        .http()
        .unwrap()
        .oneshot(from_peer(request, PEER))
        .await
        .unwrap();
    let retry = response
        .headers()
        .get(RETRY_AFTER)
        .map(|value| value.to_str().unwrap().parse().unwrap());
    (response.status(), retry)
}

/// 前跳：用满的计数按已过期处理，回到满额。后跳：领先服务器时钟一小时的计数当场改写为刚用满，
/// handler 计数与 HTTP 分档都只等一个发放间隔，服务器时钟再走过一个间隔就放行；修正前要等满一小时。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_REDIS_URL and the faketime image of the same server (KXED_TEST_REDIS_FAKETIME_IMAGE or KXED_TEST_VALKEY_FAKETIME_IMAGE)"]
async fn shared_redis_wall_clock_jumps_lock_a_key_for_at_most_one_emission() {
    let (image, scheme) = faketime_image();
    let server = FakeClockServer::start(&image, scheme);
    let mut running = process(&server.url).await;
    let limiter = running.require_state::<RateLimiter>().unwrap();

    let forward = unique("forward");
    assert_eq!(
        limiter.hit(&QUOTA, &forward, 3).await.unwrap().remaining(),
        0
    );
    server.jump_to(JUMP_SECS);
    assert_eq!(limiter.peek(&QUOTA, &forward).await.unwrap().remaining(), 3);

    let backward = unique("backward");
    assert_eq!(
        limiter.hit(&QUOTA, &backward, 3).await.unwrap().remaining(),
        0
    );
    assert_eq!(tight(&running).await.0, StatusCode::OK);
    assert_eq!(tight(&running).await.0, StatusCode::TOO_MANY_REQUESTS);
    server.jump_to(0);
    match limiter.hit(&QUOTA, &backward, 1).await {
        Err(RateLimitError::Limited { retry_after }) => {
            assert!(retry_after <= EMISSION, "{retry_after:?}");
        }
        other => {
            panic!("a key ahead of the server clock must be limited for one emission: {other:?}")
        }
    }
    let (status, retry) = tight(&running).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(matches!(retry, Some(1 | 2)), "{retry:?}");

    server.jump_to(EMISSION.as_secs() as i64 + 1);
    assert_eq!(
        limiter.hit(&QUOTA, &backward, 1).await.unwrap().remaining(),
        0
    );
    assert_eq!(tight(&running).await.0, StatusCode::OK);
    running.shutdown().await.unwrap();
}
