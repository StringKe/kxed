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
    let running = App::new()
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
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
