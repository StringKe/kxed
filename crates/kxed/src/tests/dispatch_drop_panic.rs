//! 被调用方取消、执行侧超时丢弃的 dispatch handler 析构时 panic：计入 handler panic，进程不进入终局失败。

use super::dispatch::{
    caller_ctx, dispatch_runtime, dispatch_runtime_with_capability, wait_for_dispatch_mesh,
    StructuredDispatchError,
};
use super::*;
use std::sync::atomic::AtomicUsize;

static ENTERED: AtomicUsize = AtomicUsize::new(0);

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("dispatch state with business data");
    }
}

#[dispatch]
async fn abandoned_dispatch(
    _ctx: &AppCtx,
    value: u32,
) -> std::result::Result<u32, StructuredDispatchError> {
    let _state = PanicsOnDrop;
    ENTERED.fetch_add(1, Ordering::SeqCst);
    std::future::pending::<()>().await;
    Ok(value)
}

fn abandoned_frame() -> (u16, Bytes) {
    let identity = concat!(env!("CARGO_CRATE_NAME"), "::abandoned_dispatch");
    let registration = crate::mailbox::dispatch_registration(kxed_core::key_of(identity))
        .expect("abandoned_dispatch is registered");
    let frame = crate::__private::dispatch_request(
        registration.key,
        identity,
        registration.version,
        &7_u32,
    )
    .expect("frame");
    (crate::__private::DISPATCH_KIND, frame)
}

async fn wait_entered() {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while ENTERED.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("dispatch handler never started");
}

/// 上限短于执行侧 5s 期限：计数只能来自被取消的那次析构，而不是超时分支。
async fn wait_for_handler_panics(runtime: &Arc<Runtime>, count: u64) {
    let line = format!("kxed_handler_panic_total {count}\n");
    let found = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !runtime.render_metrics().contains(&line) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "metrics never contained {line}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_dispatch_cancelled_by_its_caller_contains_the_drop_panic() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    ENTERED.store(0, Ordering::SeqCst);
    let remote = dispatch_runtime(1_300, None).await;
    let seed = remote.fabric.gossip_advertise().expect("remote gossip");
    let caller = dispatch_runtime_with_capability(1_400, Some(seed.to_string()), false).await;
    wait_for_dispatch_mesh(&caller.fabric, &remote.fabric).await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while caller.fabric.eligible_task_loads().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("remote did not become a dispatch candidate");
    let ctx = caller_ctx(&caller);

    let call = tokio::spawn(async move { abandoned_dispatch(&ctx, 7).await });
    wait_entered().await;
    call.abort();
    wait_for_handler_panics(&remote, 1).await;

    assert_eq!(remote.fabric.task_failures(), Vec::<String>::new());
    assert_eq!(remote.fabric.session_count(), 1);
    caller.shutdown().await.expect("caller shutdown");
    remote.shutdown().await.expect("remote shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_ask_abandoned_by_its_caller_contains_the_drop_panic() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    ENTERED.store(0, Ordering::SeqCst);
    let runtime = dispatch_runtime(1_500, None).await;
    let (kind, frame) = abandoned_frame();
    let fabric = runtime.fabric.clone();

    let ask = tokio::spawn(async move {
        fabric
            .ask(Dest::Local, kind, frame, Duration::from_secs(30))
            .await
    });
    wait_entered().await;
    ask.abort();
    wait_for_handler_panics(&runtime, 1).await;

    assert_eq!(runtime.fabric.task_failures(), Vec::<String>::new());
    runtime.shutdown().await.expect("local shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locally_routed_dispatch_aborted_by_its_caller_contains_the_drop_panic() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    ENTERED.store(0, Ordering::SeqCst);
    let runtime = dispatch_runtime(1_700, None).await;
    let ctx = caller_ctx(&runtime);

    let call = tokio::spawn(async move { abandoned_dispatch(&ctx, 7).await });
    wait_entered().await;
    call.abort();
    wait_for_handler_panics(&runtime, 1).await;

    let joined = call.await.expect_err("the dispatch was aborted");
    assert!(joined.is_cancelled(), "{joined:?}");
    assert_eq!(runtime.fabric.task_failures(), Vec::<String>::new());
    runtime.shutdown().await.expect("local shutdown");
}

#[tokio::test]
async fn a_dispatch_timing_out_with_a_panicking_drop_answers_gateway_timeout() {
    let _app_guard = APP_SLOT.clone().lock_owned().await;
    let runtime = dispatch_runtime(1_600, None).await;
    let ctx = caller_ctx(&runtime);
    let (kind, frame) = abandoned_frame();

    tokio::time::pause();
    let executed = runtime
        .fabric
        .ask(Dest::Local, kind, frame, Duration::from_secs(30))
        .await;
    let in_process = abandoned_dispatch(&ctx, 7).await;
    tokio::time::resume();
    drop(ctx);

    let error = executed.expect_err("the handler never answers");
    assert_eq!(
        crate::mailbox::dispatch_error_from_ask(error),
        DispatchError::Timeout
    );
    assert_eq!(
        in_process,
        Err(StructuredDispatchError::Transport {
            status: StatusCode::GATEWAY_TIMEOUT.as_u16(),
            message: "dispatch timed out".to_owned(),
        })
    );
    assert!(runtime
        .render_metrics()
        .contains("kxed_handler_panic_total 2\n"));
    assert_eq!(runtime.fabric.task_failures(), Vec::<String>::new());
    runtime.shutdown().await.expect("local shutdown");
}
