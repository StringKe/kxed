use super::http::{Client, Reply};
use super::{runtime, yielded};
use crate::run::{saturate_then, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::App;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CONNECTION_BUFFER: usize = 16 * 1024;
/// 431 之后服务端关闭连接，限制其速率使窗口内新建连接留在回环临时端口容量之内。
const OVERSIZED_PER_SECOND: u64 = 200;

/// 按 `turn` 轮换：请求头超出每连接缓冲（431）与距缓冲还有 1 KiB 的请求头（200）。
struct Mix {
    client: Client,
    started: Instant,
    oversized: AtomicU64,
    turn: AtomicU64,
    fitting: String,
    overflowing: String,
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
        if turn.is_multiple_of(4) && self.paced_oversized() {
            let reply = self.get(&self.overflowing).await?;
            return match reply.status {
                431 => Ok(Outcome::Rejected),
                other => Err(format!(
                    "an oversized request head was answered with HTTP {other}"
                )),
            };
        }
        let reply = self.get(&self.fitting).await?;
        match reply.status {
            200 if reply.body == b"ok" => Ok(Outcome::Accepted),
            other => Err(format!(
                "a fitting request head was answered with HTTP {other}"
            )),
        }
    }

    async fn get(&self, padding: &str) -> Result<Reply, String> {
        self.client
            .send("GET", "/", &[("X-Pad", padding)], None)
            .await
    }
}

pub(crate) async fn request_heads(window: Duration) -> Result<Report, String> {
    let running = App::new()
        .runtime_config(runtime(&[])?)
        .routes(|router| {
            router.get("/", || async { "ok" });
        })
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let mix = Arc::new(Mix {
        client: Client::new(running.http_addr()),
        started: Instant::now(),
        oversized: AtomicU64::new(0),
        turn: AtomicU64::new(0),
        fitting: "p".repeat(CONNECTION_BUFFER - 1_024),
        overflowing: "p".repeat(CONNECTION_BUFFER + 1_024),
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
            match mix.get(&mix.fitting).await?.status {
                200 => Ok(()),
                status => Err(format!("a recovered request answered {status}")),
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
