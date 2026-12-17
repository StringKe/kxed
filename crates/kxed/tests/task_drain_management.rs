use kxed::prelude::*;
use kxed::task::{NormalTask, TaskCtx, TaskMode, TaskSpec};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::TaskDrainStatus;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

#[derive(Default)]
struct DrainProbe {
    entered: AtomicBool,
    entered_notify: Notify,
    saw_drain: AtomicBool,
}

struct DrainProbeHandle(Arc<DrainProbe>);

#[derive(Clone, Serialize, Deserialize)]
struct DrainProbeTask;

impl TaskSpec for DrainProbeTask {
    type Output = ();
    type Error = AppErr;
    const KEY: u64 = 44_991;
    const NAME: &'static str = "test.management.drain-probe";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for DrainProbeTask {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let probe = &ctx.require_state::<DrainProbeHandle>()?.0;
        probe.entered.store(true, Ordering::Release);
        probe.entered_notify.notify_waiters();
        ctx.drain_token().cancelled().await;
        probe.saw_drain.store(ctx.is_draining(), Ordering::Release);
        Ok(())
    }
}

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_port_exposes_task_drain_endpoints_and_triggers_drain_token() {
    let probe = Arc::new(DrainProbe::default());
    let loader = kxed::config::ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap();
    let running = App::new()
        .config(loader)
        .provide(DrainProbeHandle(probe.clone()))
        .start()
        .await
        .expect("start app");
    let public_addr = running.http_addr();
    let mgmt_addr = running.management_addr().expect("management addr");

    // 业务端口绝不暴露 /drain/tasks 与 /drain/tasks/resume。
    let (pub_status, _) = http_call(public_addr, "GET", "/drain/tasks").await;
    assert_eq!(pub_status, 404);
    let (pub_post, _) = http_call(public_addr, "POST", "/drain/tasks").await;
    assert_eq!(pub_post, 404);
    let (pub_delete, _) = http_call(public_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(pub_delete, 404);
    let (pub_resume, _) = http_call(public_addr, "POST", "/drain/tasks/resume").await;
    assert_eq!(pub_resume, 404);

    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let before: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert_eq!(before, TaskDrainStatus::idle());

    let service = running.app().tasks().unwrap();
    service.register_normal::<DrainProbeTask>().unwrap();
    let handle = running.app().submit(DrainProbeTask).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !probe.entered.load(Ordering::Acquire) {
            probe.entered_notify.notified().await;
        }
    })
    .await
    .unwrap();

    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let running_status: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!running_status.draining);
    assert!(running_status.in_flight > 0);

    let (status, body) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    let draining_status: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(draining_status.draining);

    tokio::time::timeout(EVENT_LIMIT, handle.output())
        .await
        .unwrap()
        .unwrap();
    assert!(probe.saw_drain.load(Ordering::Acquire));

    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let after: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(after.draining);
    assert_eq!(after.in_flight, 0);

    // 解除预排空（DELETE /drain/tasks）后恢复未排空状态，且幂等可重入。
    let (status, body) = http_call(mgmt_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(status, 200);
    let resumed: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!resumed.draining);
    assert_eq!(resumed.in_flight, 0);

    let (status, body) = http_call(mgmt_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(status, 200);
    let idempotent: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!idempotent.draining);

    // 再次进入预排空并通过 POST /drain/tasks/resume 解除，新提交的任务拿到未取消的 drain_token 并正常执行。
    let (status, _) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    let (status, body) = http_call(mgmt_addr, "POST", "/drain/tasks/resume").await;
    assert_eq!(status, 200);
    let resumed_via_post: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!resumed_via_post.draining);

    probe.entered.store(false, Ordering::Release);
    probe.saw_drain.store(false, Ordering::Release);
    let handle2 = running.app().submit(DrainProbeTask).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while !probe.entered.load(Ordering::Acquire) {
            probe.entered_notify.notified().await;
        }
    })
    .await
    .unwrap();
    assert!(
        !probe.saw_drain.load(Ordering::Acquire),
        "new task after resume must not see cancelled drain_token"
    );

    // 再次触发预排空让第二个任务退出并验证停机后不可恢复。
    let (status, _) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    tokio::time::timeout(EVENT_LIMIT, handle2.output())
        .await
        .unwrap()
        .unwrap();
    assert!(probe.saw_drain.load(Ordering::Acquire));

    running.shutdown().await.expect("shutdown");
    let (resumed_after_shutdown, final_status) = service.resume_task_drain();
    assert!(!resumed_after_shutdown);
    assert!(final_status.draining);
}

#[derive(Default)]
struct WorkerDrainProbe {
    start_batch: Notify,
    batch_entered: Notify,
    release_batch: Notify,
    resumed_after_pause: AtomicBool,
    resumed_notify: Notify,
    batches_completed: std::sync::atomic::AtomicUsize,
}

struct BackgroundWorkerTestPlugin {
    probe: Arc<WorkerDrainProbe>,
    shutdown_gate_entered: Arc<Notify>,
    shutdown_gate_release: Arc<Notify>,
}

impl kxed::plugin::Plugin for BackgroundWorkerTestPlugin {
    async fn start(&mut self, ctx: kxed::plugin::PluginRun) -> kxed::plugin::PluginResult {
        let probe = Arc::clone(&self.probe);
        let stop = ctx.stop_token();
        let drain = ctx.background_drain();
        ctx.spawn_worker("test-background-batch-worker", async move {
            let mut saw_pause = false;
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    () = probe.start_batch.notified() => {}
                }
                let batch = loop {
                    if let Some(guard) = drain.try_enter_batch() {
                        if saw_pause {
                            probe.resumed_after_pause.store(true, Ordering::Release);
                            probe.resumed_notify.notify_waiters();
                        }
                        break guard;
                    }
                    saw_pause = true;
                    tokio::select! {
                        biased;
                        () = stop.cancelled() => return Ok(()),
                        () = drain.wait_resumed() => {}
                    }
                };
                probe.batch_entered.notify_waiters();
                tokio::select! {
                    biased;
                    () = stop.cancelled() => {
                        drop(batch);
                        break;
                    }
                    () = probe.release_batch.notified() => {}
                }
                probe.batches_completed.fetch_add(1, Ordering::AcqRel);
                drop(batch);
            }
            Ok(())
        })?;
        Ok(())
    }

    async fn begin_drain(&mut self, _ctx: kxed::plugin::PluginStop) -> kxed::plugin::PluginResult {
        self.shutdown_gate_entered.notify_waiters();
        let _ = tokio::time::timeout(EVENT_LIMIT, self.shutdown_gate_release.notified()).await;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn background_worker_drain_pause_inflight_resume_and_shutdown_409() {
    let probe = Arc::new(WorkerDrainProbe::default());
    let shutdown_gate_entered = Arc::new(Notify::new());
    let shutdown_gate_release = Arc::new(Notify::new());

    let loader = kxed::config::ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.role", "worker")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(BackgroundWorkerTestPlugin {
            probe: Arc::clone(&probe),
            shutdown_gate_entered: Arc::clone(&shutdown_gate_entered),
            shutdown_gate_release: Arc::clone(&shutdown_gate_release),
        })
        .start()
        .await
        .expect("start worker app");

    let mgmt_addr = running.management_addr().expect("management addr");
    let bg = running.app().background_drain();
    let token_before_pause = bg.token();
    assert!(!token_before_pause.is_cancelled());

    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<TaskDrainStatus>(&body).unwrap(),
        TaskDrainStatus::idle()
    );

    // 1. Worker 进入活跃批次：GET /drain/tasks 必须把自定义后台批次计入 in_flight。
    let entered = probe.batch_entered.notified();
    tokio::pin!(entered);
    entered.as_mut().enable();
    probe.start_batch.notify_one();
    tokio::time::timeout(EVENT_LIMIT, entered)
        .await
        .expect("worker entered batch");

    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let during_batch: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!during_batch.draining);
    assert_eq!(during_batch.in_flight, 1);

    // 2. POST /drain/tasks 激活暂停令牌，in_flight 在批次守卫释放前维持为 1，且新批次被拒绝。
    let (status, body) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    let paused: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(paused.draining);
    assert_eq!(paused.in_flight, 1);
    assert!(token_before_pause.is_cancelled());
    assert!(bg.try_enter_batch().is_none());

    // 释放批次守卫后 in_flight 归零（供 ./<app> drain --wait 退出等待）。
    probe.release_batch.notify_one();
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
            assert_eq!(status, 200);
            let snap: TaskDrainStatus = serde_json::from_str(&body).unwrap();
            if snap.draining && snap.in_flight == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("in_flight must reach 0 after batch guard drops");

    // 暂停期间尝试启动下一批：worker 停在 wait_resumed，不进入新批次。
    probe.start_batch.notify_one();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let (status, body) = http_call(mgmt_addr, "GET", "/drain/tasks").await;
    assert_eq!(status, 200);
    let still_paused: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(still_paused.draining);
    assert_eq!(still_paused.in_flight, 0);

    // 3. DELETE /drain/tasks 恢复后，旧 worker 解除暂停进入新批次，且新 token 未取消。
    let batch2_entered = probe.batch_entered.notified();
    tokio::pin!(batch2_entered);
    batch2_entered.as_mut().enable();
    let (status, body) = http_call(mgmt_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(status, 200);
    let resumed: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!resumed.draining);
    assert!(!bg.token().is_cancelled());

    tokio::time::timeout(EVENT_LIMIT, batch2_entered)
        .await
        .expect("worker must resume and enter batch 2 after DELETE /drain/tasks");
    assert!(probe.resumed_after_pause.load(Ordering::Acquire));

    probe.release_batch.notify_one();
    tokio::time::timeout(EVENT_LIMIT, async {
        while bg.in_flight() > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("batch 2 completes");

    // 4. POST /drain/tasks -> POST /drain/tasks/resume 同样解除暂停。
    let (status, _) = http_call(mgmt_addr, "POST", "/drain/tasks").await;
    assert_eq!(status, 200);
    assert!(bg.is_draining());
    let (status, body) = http_call(mgmt_addr, "POST", "/drain/tasks/resume").await;
    assert_eq!(status, 200);
    let resumed_post: TaskDrainStatus = serde_json::from_str(&body).unwrap();
    assert!(!resumed_post.draining);
    assert!(!bg.is_draining());

    // 5. 已进入停机阶段时，DELETE /drain/tasks 与 POST /drain/tasks/resume 均返回 409 Conflict 且保持 draining=true。
    let entered_shutdown = shutdown_gate_entered.notified();
    tokio::pin!(entered_shutdown);
    entered_shutdown.as_mut().enable();
    let shutdown_task = tokio::spawn(running.shutdown());
    tokio::time::timeout(EVENT_LIMIT, entered_shutdown)
        .await
        .expect("entered shutdown begin_drain");

    let (del_status, del_body) = http_call(mgmt_addr, "DELETE", "/drain/tasks").await;
    assert_eq!(
        del_status, 409,
        "DELETE /drain/tasks during shutdown: {del_body}"
    );
    let del_snap: TaskDrainStatus = serde_json::from_str(&del_body).unwrap();
    assert!(del_snap.draining);

    let (post_status, post_body) = http_call(mgmt_addr, "POST", "/drain/tasks/resume").await;
    assert_eq!(
        post_status, 409,
        "POST /drain/tasks/resume during shutdown: {post_body}"
    );
    let post_snap: TaskDrainStatus = serde_json::from_str(&post_body).unwrap();
    assert!(post_snap.draining);

    shutdown_gate_release.notify_waiters();
    shutdown_task
        .await
        .expect("shutdown join")
        .expect("shutdown ok");
    assert!(!bg.cancel_drain());
    assert!(bg.is_draining());
}
