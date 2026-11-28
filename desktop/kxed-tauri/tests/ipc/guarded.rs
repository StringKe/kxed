//! IPC 流与 `/_rpc` 的 SSE 走同一个 `GuardedStream`；`idempotencyKey` 在本机进入 `Caller`，转发时原样带给远程。

use crate::support::{call, code, desktop, keychain, remote, stream, until, Frames, Local, MAIN};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// 登出清除本地快照后，本机流在单个身份复查周期内以终局帧 `authentication_expired` 收尾并关闭通道。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_out_ends_a_local_stream_with_an_expired_frame() {
    let (mut far, address) = remote(true).await;
    let mut near = Local::mixed(&address).boot().await;
    let desktop = desktop(&near, &keychain());
    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    let frames: Frames = Arc::new(Mutex::new(Vec::new()));
    let running = {
        let desktop = desktop.clone();
        let frames = frames.clone();
        tokio::spawn(async move { stream(&desktop, "test.local.watch", "watch", &frames).await })
    };
    until(async || desktop.open_calls() == 1).await;
    call(&desktop, "test.logout", Value::Null).await.unwrap();
    let signed_out = Instant::now();
    running.await.unwrap().unwrap();
    assert!(
        signed_out.elapsed()
            < kxed_core::stream_guard::REVALIDATE_INTERVAL + crate::revocation::TIMER_SLACK,
        "the stream outlived the sign-out by {:?}",
        signed_out.elapsed()
    );
    {
        let frames = frames.lock().unwrap();
        assert_eq!(frames.len(), 1, "{frames:?}");
        assert_eq!(frames[0]["kind"], "error");
        assert_eq!(frames[0]["payload"]["error"], "authentication_expired");
    }
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

async fn keyed(
    desktop: &kxed_tauri::Desktop,
    name: &str,
    key: Option<&str>,
) -> Result<Value, Value> {
    desktop
        .run(
            &MAIN,
            name,
            Value::Null,
            "keyed",
            key,
            None::<fn(Value) -> bool>,
        )
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_idempotency_key_reaches_local_and_forwarded_calls() {
    let (mut far, address) = remote(true).await;
    let mut near = Local::mixed(&address).boot().await;
    let desktop = desktop(&near, &keychain());
    call(&desktop, "test.login", json!({ "subject": "ann" }))
        .await
        .unwrap();
    assert_eq!(
        keyed(&desktop, "test.local.key", Some("import-7")).await,
        Ok(json!("user:3:ann:import-7"))
    );
    assert_eq!(
        keyed(&desktop, "test.key", Some("import-7")).await,
        Ok(json!("user:3:ann:import-7")),
        "the remote scopes the forwarded key by the token's user"
    );
    assert_eq!(
        keyed(&desktop, "test.local.key", None).await,
        Ok(Value::Null)
    );
    let invalid = keyed(&desktop, "test.local.key", Some(""))
        .await
        .unwrap_err();
    assert_eq!(code(&invalid), (400, "task_invalid_idempotency_key"));
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}
