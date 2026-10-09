//! `ctx.resident::<R>(id)` 取引用不会失败，非法 id 在调用时才报 400 `resident_invalid_id`；
//! 声明里没写上限的 Resident 消息与 Task 输入缺省取协议上限，远超旧缺省 16 KiB 的载荷照常往返。

use crate::support::ephemeral;
use kxed::limits::MAX_TASK_INPUT_BYTES;
use kxed::prelude::*;
use kxed::resident::ResidentCallError;
use kxed::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LARGE: usize = 60_000;

struct Echo;

#[derive(Debug, Serialize, Deserialize)]
struct Shout(String);

#[resident]
impl Resident for Echo {
    async fn activate(_: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Echo)
    }
}

#[handles]
impl Handles<Shout> for Echo {
    type Reply = usize;

    async fn handle(&mut self, message: Shout, _: &ResidentCtx) -> Result<usize, AppErr> {
        Ok(message.0.len())
    }
}

#[derive(Serialize, Deserialize)]
struct BulkDigest {
    body: String,
}

#[task]
impl NormalTask for BulkDigest {
    async fn run(self, _: &TaskCtx) -> Result<usize, AppErr> {
        Ok(self.body.len())
    }
}

async fn shout(ctx: AppCtx, Path(room): Path<String>) -> Result<String, AppErr> {
    let length = ctx
        .resident::<Echo>(room)
        .call(Shout("hi".to_owned()))
        .await?;
    Ok(length.to_string())
}

async fn http_get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response)).await;
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_resident_id_fails_the_call_not_the_reference() {
    let running = App::new()
        .config(ephemeral())
        .routes(|router| {
            router.get("/shout/{room}", shout);
        })
        .start()
        .await
        .expect("start");

    let response = http_get(running.http, "/shout/lobby").await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("\r\n\r\n2"), "{response}");

    let reference = running.resident::<Echo>("");
    let error = reference
        .call(Shout("hi".to_owned()))
        .await
        .expect_err("an empty id must be rejected at the call");
    assert!(
        matches!(error, ResidentCallError::InvalidId(_)),
        "{error:?}"
    );
    let error = AppErr::from(error);
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("resident_invalid_id"));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undeclared_limits_default_to_the_protocol_limits() {
    const { assert!(LARGE < MAX_TASK_INPUT_BYTES) };
    let running = App::new().config(ephemeral()).start().await.expect("start");

    let length = running
        .resident::<Echo>("bulk")
        .call(Shout("x".repeat(LARGE)))
        .await
        .expect("a call near the protocol limit");
    assert_eq!(length, LARGE);

    let task = running
        .submit(BulkDigest {
            body: "y".repeat(LARGE),
        })
        .await
        .expect("an input near the protocol limit");
    assert_eq!(task.output().await.expect("Task output"), LARGE);
    running.shutdown().await.expect("shutdown");
}
