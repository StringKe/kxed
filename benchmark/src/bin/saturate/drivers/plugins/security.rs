use super::http::{Client, Reply};
use super::{runtime, yielded};
use crate::run::{saturate_then, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::plugins::security::SecurityPlugin;
use kxed::serde_json::json;
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BODY_LIMIT: usize = 64 * 1024;
const FORWARDED_BUDGET: usize = 2_048;
const RATE_BUCKETS: u64 = 65_536;
const HOT_ADDRESS: &str = "198.51.100.7";
/// 超长 body 的 413 之后连接不可复用，限制其速率使窗口内新建连接留在回环临时端口容量之内。
const OVERSIZED_PER_SECOND: u64 = 200;

fn configure(router: &mut kxed::Router) {
    router
        .get("/", || async { "ok" })
        .post("/echo", |body: kxed::axum::body::Bytes| async move {
            body.len().to_string()
        });
}

/// 按 `turn` 轮换：超长 body、恰好上限的 body、超出 2048 字节的来源头、恰好 2048 字节的来源头、
/// 单个热点地址打穿令牌桶、随机地址铺满 65536 个桶。
struct Mix {
    client: Client,
    started: Instant,
    oversized: AtomicU64,
    turn: AtomicU64,
    exact_body: Vec<u8>,
    long_body: Vec<u8>,
}

impl Mix {
    fn paced_oversized(&self) -> bool {
        let budget = self.started.elapsed().as_millis() as u64 * OVERSIZED_PER_SECOND / 1_000;
        self.oversized
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |issued| {
                (issued < budget).then_some(issued + 1)
            })
            .is_ok()
    }

    async fn once(self: Arc<Self>) -> Result<Outcome, String> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed);
        let random = random_address(turn);
        match turn % 8 {
            0 if self.paced_oversized() => {
                let reply = self.post(&random, &self.long_body).await?;
                expect_rejected(&reply, "an oversized body")
            }
            0 | 1 => {
                let reply = self.post(&random, &self.exact_body).await?;
                if reply.status == 200 && reply.body != BODY_LIMIT.to_string().as_bytes() {
                    return Err("the handler saw a truncated body".into());
                }
                classify(&reply)
            }
            2 => {
                let forwarded = padded_forwarded(&random, FORWARDED_BUDGET + 1);
                let reply = self.get(&random, Some(&forwarded)).await?;
                expect_rejected(&reply, "an oversized forwarded header")
            }
            3 => {
                let forwarded = padded_forwarded(&random, FORWARDED_BUDGET);
                classify(&self.get(&random, Some(&forwarded)).await?)
            }
            4 | 5 => classify(&self.get(HOT_ADDRESS, None).await?),
            _ => classify(&self.get(&random, None).await?),
        }
    }

    async fn get(&self, address: &str, forwarded: Option<&str>) -> Result<Reply, String> {
        let mut headers = vec![("X-Forwarded-For", address)];
        if let Some(forwarded) = forwarded {
            headers.push(("Forwarded", forwarded));
        }
        self.client.send("GET", "/", &headers, None).await
    }

    async fn post(&self, address: &str, body: &[u8]) -> Result<Reply, String> {
        self.client
            .send("POST", "/echo", &[("X-Forwarded-For", address)], Some(body))
            .await
    }
}

fn random_address(turn: u64) -> String {
    let mixed = turn.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29) as u32;
    let [a, b, c, d] = mixed.to_be_bytes();
    format!("{}.{b}.{c}.{d}", a.max(1))
}

/// 来源头字节预算覆盖全部来源头之和：`x-forwarded-for` 决定 key，`forwarded` 只用来凑满预算。
fn padded_forwarded(address: &str, total: usize) -> String {
    let prefix = "for=192.0.2.1;by=";
    format!(
        "{prefix}{}",
        "p".repeat(total - address.len() - prefix.len())
    )
}

fn classify(reply: &Reply) -> Result<Outcome, String> {
    match reply.status {
        200 => Ok(Outcome::Accepted),
        413 | 429 | 503 => Ok(Outcome::Rejected),
        other => Err(format!("unexpected HTTP status {other}")),
    }
}

fn expect_rejected(reply: &Reply, what: &str) -> Result<Outcome, String> {
    match reply.status {
        413 | 429 | 503 => Ok(Outcome::Rejected),
        other => Err(format!("{what} was answered with HTTP {other}")),
    }
}

pub(crate) async fn request_limits(window: Duration) -> Result<Report, String> {
    let runtime = runtime(&[
        ("security.body_limit_bytes", json!(BODY_LIMIT)),
        ("security.rate_limit.requests_per_second", json!(1_000)),
        ("security.rate_limit.burst", json!(1_000)),
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        (
            "security.trusted_proxy.rate_key_buckets",
            json!(RATE_BUCKETS),
        ),
    ])?;
    let running = App::new()
        .runtime_config(runtime)
        .routes(configure)
        .plugin(SecurityPlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let mix = Arc::new(Mix {
        client: Client::new(running.http_addr()),
        started: Instant::now(),
        oversized: AtomicU64::new(0),
        turn: AtomicU64::new(0),
        exact_body: vec![b'b'; BODY_LIMIT],
        long_body: vec![b'b'; BODY_LIMIT + 1],
    });
    let load = {
        let mix = mix.clone();
        move || -> LoadFuture {
            let mix = mix.clone();
            Box::pin(async move { yielded(mix.once().await).await })
        }
    };
    let probe = {
        let mix = mix.clone();
        async move {
            let fresh = "203.0.113.200";
            let forwarded = padded_forwarded(fresh, FORWARDED_BUDGET);
            let get = mix.get(fresh, Some(&forwarded)).await?;
            let post = mix.post(fresh, &mix.exact_body).await?;
            match (get.status, post.status) {
                (200, 200) => Ok(()),
                statuses => Err(format!("recovered requests answered {statuses:?}")),
            }
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(100),
        overflow: Overflow::Rejects,
    };
    let release = move || mix.client.close_idle();
    let report = saturate_then(window, plan, load, release, probe).await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
