use super::http_shutdown::http_shutdown_runtime;
use super::*;
use crate::runtime::HttpConnectionDrain;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_DEADLINE};
use tokio::sync::Semaphore;

/// 响应体在连接 future 里析构时才往 after_response tracker spawn，drain 此前已看到它关闭且为空；
/// 连接清空之后 drain 仍要等这个任务结束才算收敛。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_response_spawned_after_the_drain_saw_it_empty_is_still_awaited() {
    let runtime = http_shutdown_runtime().await;
    let respond = Arc::new(Semaphore::new(0));
    let finish = Arc::new(Semaphore::new(0));
    let ran = Arc::new(AtomicBool::new(false));
    let connection = {
        let (respond, finish, ran) = (respond.clone(), finish.clone(), ran.clone());
        let after_response = runtime.http_after_response.clone();
        async move {
            let _respond = respond.acquire().await.expect("respond gate");
            after_response.spawn(async move {
                let _finish = finish.acquire().await.expect("finish gate");
                ran.store(true, Ordering::Release);
            });
        }
    };
    runtime.http_connections.spawn(connection);

    let deadline = Instant::now() + UNTESTED_DEADLINE;
    let mut drain = std::pin::pin!(runtime.drain_http_connections(deadline, deadline, || {}));
    assert!(futures_util::poll!(drain.as_mut()).is_pending());
    assert!(runtime.http_after_response.is_closed() && runtime.http_after_response.is_empty());

    respond.add_permits(1);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !(runtime.http_connections.is_empty() && !runtime.http_after_response.is_empty()) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the connection ends after spawning its after_response task");
    assert!(
        futures_util::poll!(drain.as_mut()).is_pending(),
        "the drain settled while an after_response task was still running"
    );

    finish.add_permits(1);
    let drained = tokio::time::timeout(EVENT_LIMIT, drain)
        .await
        .expect("the drain settles once the after_response task ends");
    assert_eq!(drained, HttpConnectionDrain::Settled);
    assert!(ran.load(Ordering::Acquire));
    runtime.shutdown().await.expect("shutdown");
}
