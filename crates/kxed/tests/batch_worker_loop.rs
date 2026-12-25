//! 覆盖 `PluginRun::spawn_batch_worker` 真实应用生命周期：等待期 `in_flight == 0`、预排空暂停与恢复、
//! 停机排空期间完成当前批次即退、`FixedRateSkip` 调度及 `web` 角色自动跳过。

use kxed::plugin::{BatchLoopOptions, Plugin, PluginResult, PluginRun};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::TaskDrainStatus;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, mpsc};

async fn http_call(addr: SocketAddr, method: &str, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    let status: u16 = text
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

async fn drain_status(mgmt: SocketAddr) -> TaskDrainStatus {
    let (status, body) = http_call(mgmt, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    serde_json::from_str(&body).unwrap()
}

struct ControlledBatchPlugin {
    options: BatchLoopOptions,
    rounds: Arc<AtomicUsize>,
    entered_tx: mpsc::UnboundedSender<usize>,
    release_batch: Arc<Notify>,
}

impl Plugin for ControlledBatchPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let rounds = Arc::clone(&self.rounds);
        let entered_tx = self.entered_tx.clone();
        let release_batch = Arc::clone(&self.release_batch);
        ctx.spawn_batch_worker("controlled-batch-loop", self.options.clone(), move |_| {
            let rounds = Arc::clone(&rounds);
            let entered_tx = entered_tx.clone();
            let release_batch = Arc::clone(&release_batch);
            async move {
                let round = rounds.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = entered_tx.send(round);
                release_batch.notified().await;
            }
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn batch_worker_keeps_zero_in_flight_while_waiting_and_exits_after_drain_batch() {
    let wake = Arc::new(Notify::new());
    let release_batch = Arc::new(Notify::new());
    let rounds = Arc::new(AtomicUsize::new(0));
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.role", "worker")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(ControlledBatchPlugin {
            options: BatchLoopOptions::fixed_delay(Duration::from_secs(60))
                .with_initial_delay(Duration::from_secs(60))
                .with_wake(Arc::clone(&wake)),
            rounds: Arc::clone(&rounds),
            entered_tx,
            release_batch: Arc::clone(&release_batch),
        })
        .start()
        .await
        .expect("start worker app");
    let mgmt = running.management_addr().expect("management addr");
    let bg = running.app().background_drain();

    // 初始等待期间不计入 in_flight，也不触发首轮。
    assert_eq!(drain_status(mgmt).await, TaskDrainStatus::idle());
    assert_eq!(rounds.load(Ordering::SeqCst), 0);

    // 唤醒进入第 1 轮：运行期间 in_flight == 1。
    wake.notify_one();
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, entered_rx.recv())
            .await
            .expect("round 1 enters"),
        Some(1)
    );
    let active = drain_status(mgmt).await;
    assert!(!active.draining);
    assert_eq!(active.in_flight, 1);

    // 放行第 1 轮后进入轮间等待期：in_flight 必须回到 0。
    release_batch.notify_one();
    tokio::time::timeout(EVENT_LIMIT, async {
        while drain_status(mgmt).await.in_flight != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("in_flight returns to 0 while waiting");

    // 预排空暂停：唤醒不能启动第 2 轮。
    let (status, _) = http_call(mgmt, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    wake.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(rounds.load(Ordering::SeqCst), 1);
    assert_eq!(drain_status(mgmt).await.in_flight, 0);

    // 恢复排空并进入第 2 轮；第 2 轮运行期间发起停机，当前批次完成后退出且不进入第 3 轮。
    let (status, _) = http_call(mgmt, "DELETE", "/drain/tasks").await;
    assert_eq!(status, 200);
    assert_eq!(
        tokio::time::timeout(EVENT_LIMIT, entered_rx.recv())
            .await
            .expect("round 2 enters after resume"),
        Some(2)
    );
    assert_eq!(drain_status(mgmt).await.in_flight, 1);

    let shutdown = tokio::spawn(async move { running.shutdown().await });
    tokio::time::timeout(EVENT_LIMIT, async {
        while !bg.is_shutdown() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("shutdown marks drain");
    assert_eq!(bg.in_flight(), 1);
    assert_eq!(rounds.load(Ordering::SeqCst), 2);

    release_batch.notify_one();
    tokio::time::timeout(EVENT_LIMIT, shutdown)
        .await
        .expect("shutdown finishes cleanly")
        .unwrap()
        .expect("shutdown ok");
    assert_eq!(bg.in_flight(), 0);
    assert_eq!(rounds.load(Ordering::SeqCst), 2);
}

struct WebRoleSkipPlugin {
    rounds: Arc<AtomicUsize>,
}

impl Plugin for WebRoleSkipPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let rounds = Arc::clone(&self.rounds);
        ctx.spawn_batch_worker(
            "web-role-skipped-batch",
            BatchLoopOptions::fixed_rate_skip(Duration::from_millis(5)),
            move |_| {
                let rounds = Arc::clone(&rounds);
                async move {
                    rounds.fetch_add(1, Ordering::SeqCst);
                }
            },
        )
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_role_skips_spawn_batch_worker() {
    let rounds = Arc::new(AtomicUsize::new(0));
    let loader = kxed::config::ConfigLoader::testing()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(WebRoleSkipPlugin {
            rounds: Arc::clone(&rounds),
        })
        .start()
        .await
        .expect("start web app");
    tokio::task::yield_now().await;
    running.shutdown().await.expect("shutdown ok");
    assert_eq!(rounds.load(Ordering::SeqCst), 0);
}
