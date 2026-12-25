use super::RedisPlugin;
use super::connections::{
    ConnectionTasks, PROBE, STARTUP, abort_on_shutdown, await_connected, close_pool, connect_single,
};
use fred::types::ConnectHandle;
use kxed_core::plugin::PluginError;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn pending_task(dropped: &Arc<AtomicBool>) -> ConnectHandle {
    let signal = DropSignal(dropped.clone());
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _signal = signal;
        let _ = started_tx.send(());
        std::future::pending::<Result<(), fred::error::Error>>().await
    });
    started_rx.await.unwrap();
    task
}

async fn panicked_task() -> ConnectHandle {
    let task: ConnectHandle = tokio::spawn(async { panic!("router task crashed") });
    while !task.is_finished() {
        tokio::task::yield_now().await;
    }
    task
}

fn primary_and_attached(error: PluginError) -> (Box<PluginError>, Vec<PluginError>) {
    match error {
        PluginError::Rollback { primary, errors } => (primary, errors),
        other => panic!("expected every task outcome to be kept, got only {other}"),
    }
}

/// 外层期限在 quit 之后的逐个 join 处丢弃关闭 future：尚未 join 的 router task 也必须被 abort。
#[tokio::test]
async fn a_close_dropped_mid_join_still_aborts_every_connection_task() {
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    let tasks = vec![pending_task(&first).await, pending_task(&second).await];
    let close = close_pool(async { Ok(()) }, tasks, Duration::from_secs(10));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), close)
            .await
            .is_err()
    );
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !(first.load(Ordering::Acquire) && second.load(Ordering::Acquire)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a connection task outlived the dropped close");
}

#[tokio::test]
async fn emergency_drop_aborts_every_client_connection_task() {
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    let connections = ConnectionTasks::default();
    connections.hold(vec![
        pending_task(&first).await,
        pending_task(&second).await,
    ]);
    drop(RedisPlugin {
        pool: None,
        client: None,
        connections,
    });

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !(first.load(Ordering::Acquire) && second.load(Ordering::Acquire)) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

/// router task 在订阅前就以拒绝连接结束：start 不等满 startup timeout，首因是 Fred 的原始错误。
#[tokio::test]
async fn a_router_failure_before_subscription_is_the_prompt_start_cause() {
    let aborted = Arc::new(AtomicBool::new(false));
    let refused = tokio::spawn(async {
        Err::<(), _>(fred::error::Error::new(
            fred::error::ErrorKind::IO,
            "Connection refused (os error 61)",
        ))
    });
    while !refused.is_finished() {
        tokio::task::yield_now().await;
    }
    let mut plugin = RedisPlugin::new();
    plugin
        .connections
        .hold(vec![pending_task(&aborted).await, refused]);

    let never_notified = std::future::pending::<Result<(), fred::error::Error>>();
    let outcome = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        await_connected(
            &plugin.connections,
            never_notified,
            Duration::from_secs(30),
            &STARTUP,
        ),
    )
    .await
    .expect("an exited router task must end the wait before the startup timeout");
    let primary = outcome.unwrap_err();
    let message = plugin.abandon_start(primary, false).await.to_string();
    assert!(
        message.starts_with("redis connection failed: "),
        "{message}"
    );
    assert!(message.contains("refused"), "{message}");
    assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
}

/// 探测连接的 router task 在订阅前失败：ready 不等满 startup timeout，首因是 Fred 的原始错误。
#[tokio::test]
async fn a_probe_router_failure_is_the_prompt_ready_cause() {
    let refused = tokio::spawn(async {
        Err::<(), _>(fred::error::Error::new(
            fred::error::ErrorKind::IO,
            "Connection refused (os error 61)",
        ))
    });
    let never_notified = std::future::pending::<Result<(), fred::error::Error>>();
    let outcome = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        connect_single(refused, never_notified, Duration::from_secs(30), &PROBE),
    )
    .await
    .expect("an exited probe task must end the wait before the startup timeout");
    let message = outcome.expect_err("the probe must fail").to_string();
    assert!(
        message.starts_with("redis health check failed: "),
        "{message}"
    );
    assert!(message.contains("refused"), "{message}");
}

/// QUIT 期限内完成不了或失败时 abort 即完成停机，只有 task panic 才是错误。
#[tokio::test]
async fn a_quit_that_cannot_finish_aborts_and_reports_only_panics() {
    let aborted = Arc::new(AtomicBool::new(false));
    let unanswered = std::future::pending::<Result<(), fred::error::Error>>();
    let tasks = vec![pending_task(&aborted).await];
    close_pool(unanswered, tasks, Duration::from_millis(20))
        .await
        .unwrap();
    assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
    let failed = fred::error::Error::new(fred::error::ErrorKind::Timeout, "quit timed out");
    let tasks = vec![panicked_task().await];
    let error = close_pool(async { Err(failed) }, tasks, Duration::from_secs(1))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("panicked"), "{error}");
}

#[tokio::test]
async fn an_abort_shutdown_reports_every_panicked_connection_task() {
    let aborted = Arc::new(AtomicBool::new(false));
    let tasks = vec![
        pending_task(&aborted).await,
        panicked_task().await,
        panicked_task().await,
    ];
    let error = abort_on_shutdown(tasks).await.unwrap_err();
    let (primary, errors) = primary_and_attached(error);
    assert!(primary.to_string().contains("panicked"), "{primary}");
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("panicked"), "{}", errors[0]);
    assert!(aborted.load(Ordering::Acquire), "the live task is aborted");
}

#[tokio::test]
async fn a_successful_quit_reports_every_panicked_connection_task() {
    let quit = std::future::ready(Ok::<(), fred::error::Error>(()));
    let tasks = vec![panicked_task().await, panicked_task().await];
    let error = close_pool(quit, tasks, Duration::from_secs(1))
        .await
        .unwrap_err();
    let (primary, errors) = primary_and_attached(error);
    assert!(primary.to_string().contains("panicked"), "{primary}");
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("panicked"), "{}", errors[0]);
}
