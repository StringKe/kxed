use crate::prelude::*;
use crate::task::TaskOutcome;
use crate::testing::TestApp;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

static PACKED: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Pack {
    order: u64,
}

#[task]
impl NormalTask for Pack {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        PACKED.fetch_add(self.order, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Double(u32);

#[task]
impl NormalTask for Double {
    async fn run(self, _: &TaskCtx) -> Result<u32, String> {
        Ok(self.0 * 2)
    }
}

async fn pack(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    for order in [1, 2, 4] {
        ctx.submit(Pack { order }).await?;
    }
    Ok(StatusCode::ACCEPTED)
}

/// `drain_tasks` 返回时 handler 提交的三个 Task 都已执行完；`perform` 直接拿到一个 Task 的结局。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_tasks_waits_for_submitted_work_and_perform_returns_the_outcome() {
    let app = App::new().routes(|router| {
        router.post("/pack", pack);
    });
    let app = TestApp::start(app).await.unwrap();
    app.post("/pack").await.assert_status(202);
    app.drain_tasks().await;
    let packed = PACKED.load(Ordering::SeqCst);
    let doubled = app.perform(Double(21)).await;
    app.shutdown().await.unwrap();
    assert_eq!(packed, 7);
    assert!(
        matches!(doubled.as_ref(), TaskOutcome::Succeeded(42)),
        "{doubled:?}"
    );
}

/// JSON 帧按包含关系断言；服务端不再推送时 `assert_no_frame` 通过。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_json_frames_are_sent_and_asserted() {
    let app = App::new().ws("/echo", |mut socket: Ws| async move {
        while let Some(frame) = socket.recv().await? {
            if let WsFrame::Text(text) = frame {
                socket.send_text(text)?;
            }
        }
        Ok(())
    });
    let app = TestApp::start(app).await.unwrap();
    let mut socket = app.ws("/echo").await.unwrap();
    socket
        .send_json(&json!({ "kind": "chat", "text": "hi", "at": 1 }))
        .await
        .unwrap();
    let echoed = socket
        .assert_receive_json(json!({ "kind": "chat", "text": "hi" }))
        .await;
    socket.send_json(&json!([1, 2])).await.unwrap();
    let list: Vec<u8> = socket.recv_json().await.unwrap();
    socket.assert_no_frame().await;
    socket.close().await.unwrap();
    app.shutdown().await.unwrap();
    assert_eq!(echoed["at"], Value::from(1));
    assert_eq!(list, [1, 2]);
}
