//! 非流式调用的取消：`kxed_rpc_cancel` 对 resolve 与 reject 型的调用同样生效，执行被丢弃，调用以取消错误结束。

use crate::support::{call, call_as, code, desktop, keychain, until, Local};
use kxed_core::testing::EVENT_LIMIT;
use kxed_tauri::Desktop;
use serde_json::{json, Value};
use tauri::webview::PageLoadEvent;

type Running = tokio::task::JoinHandle<Result<Value, Value>>;

fn hang(desktop: &Desktop, call_id: &'static str) -> Running {
    let desktop = desktop.clone();
    tokio::spawn(async move { call_as(&desktop, "test.local.hang", Value::Null, call_id).await })
}

async fn rejected(running: Running) -> Value {
    tokio::time::timeout(EVENT_LIMIT, running)
        .await
        .expect("test.local.hang never returns, so only the cancel ends the call")
        .unwrap()
        .expect_err("a cancelled call does not return a value")
}

/// 各阶段共用 `hung` 与 `hung_dropped` 两个进程级计数，放在同一个用例里按顺序数。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_a_value_call_drops_the_procedure_and_rejects_the_call() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let running = hang(&desktop, "hang");
    until(async || crate::hung() == 1).await;
    assert_eq!(desktop.open_calls(), 1, "a value call is registered too");

    desktop.cancel("other", "hang");
    desktop.cancel("main", "elsewhere");
    assert_eq!(
        desktop.open_calls(),
        1,
        "another webview or call id leaves it running"
    );
    assert_eq!(crate::hung_dropped(), 0);

    desktop.cancel("main", "hang");
    let error = rejected(running).await;
    assert_eq!(code(&error), (499, "rpc_cancelled"));
    until(async || crate::hung_dropped() == 1).await;
    assert_eq!(desktop.open_calls(), 0);

    let reloaded = hang(&desktop, "again");
    until(async || crate::hung() == 2).await;
    desktop.cancel_webview("main");
    let error = rejected(reloaded).await;
    assert_eq!(code(&error).1, "rpc_cancelled");
    until(async || crate::hung_dropped() == 2).await;
    assert_eq!(desktop.open_calls(), 0);

    only_a_started_page_load_cancels_the_value_calls_of_that_webview(&desktop).await;
    near.shutdown().await.unwrap();
}

/// 只有 Started 取消该 webview 的值调用；Finished 到达时新页面可能已发出调用（`desk.login`），不能取消。
async fn only_a_started_page_load_cancels_the_value_calls_of_that_webview(desktop: &Desktop) {
    let before = (crate::hung(), crate::hung_dropped());
    let running = hang(desktop, "login");
    until(async || crate::hung() == before.0 + 1).await;

    kxed_tauri::page_load(desktop, "main", PageLoadEvent::Finished);
    kxed_tauri::page_load(desktop, "other", PageLoadEvent::Started);
    assert_eq!(
        desktop.open_calls(),
        1,
        "a finished load or another webview leaves the call running"
    );
    assert_eq!(crate::hung_dropped(), before.1);

    kxed_tauri::page_load(desktop, "main", PageLoadEvent::Started);
    let error = rejected(running).await;
    assert_eq!(code(&error), (499, "rpc_cancelled"));
    until(async || crate::hung_dropped() == before.1 + 1).await;
    assert_eq!(desktop.open_calls(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_value_call_leaves_nothing_to_cancel() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    assert_eq!(
        call(&desktop, "test.local.ping", Value::Null).await,
        Ok(json!("pong"))
    );
    assert_eq!(desktop.open_calls(), 0);
    desktop.cancel("main", "value");
    near.shutdown().await.unwrap();
}
