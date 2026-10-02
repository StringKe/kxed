use bytes::Bytes;
use kxed_core::plugin::{
    Plugin, PluginDependencies, PluginDrain, PluginFuture, PluginManager, PluginShutdown,
};
use kxed_task::{
    InstanceTrigger, NormalTask, RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection,
    TaskContext, TaskFuture, TaskId, TaskMode, TaskOptions, TaskOrigin, TaskPlugin, TaskService,
    TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

static STARTED: Notify = Notify::const_new();
static DROPPED: AtomicBool = AtomicBool::new(false);
static RUNS: AtomicUsize = AtomicUsize::new(0);
static CLOSED_AFTER_HANDLER: AtomicBool = AtomicBool::new(false);
/// 用例共用进程级观测点，必须串行执行才能读出确定的计数。
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn reset_observers() {
    DROPPED.store(false, Ordering::Release);
    RUNS.store(0, Ordering::Release);
    CLOSED_AFTER_HANDLER.store(false, Ordering::Release);
}

struct BusinessResource;

impl Plugin for BusinessResource {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.after::<TaskPlugin>();
    }

    fn shutdown<'a>(&'a mut self, _: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async {
            CLOSED_AFTER_HANDLER.store(DROPPED.load(Ordering::Acquire), Ordering::Release);
            Ok(())
        })
    }
}

static LATER_DRAIN_BUDGET: std::sync::Mutex<Option<Duration>> = std::sync::Mutex::new(None);

/// 先于 TaskPlugin 注册、后于它 drain，记录轮到自己时剩下的停机预算。
struct LaterDrain;

impl Plugin for LaterDrain {
    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            *LATER_DRAIN_BUDGET.lock().unwrap() = Some(ctx.remaining());
            Ok(())
        })
    }
}

async fn booted_plugin_service(budget: Duration) -> (PluginManager, std::sync::Arc<TaskService>) {
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.register(BusinessResource).unwrap();
    manager.set_shutdown_timeout(budget);
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<PendingTask>().unwrap();
    (manager, service)
}

struct DropSignal;

impl Drop for DropSignal {
    fn drop(&mut self) {
        DROPPED.store(true, Ordering::Release);
    }
}

#[derive(Serialize, Deserialize)]
struct PendingTask(bool);

impl TaskSpec for PendingTask {
    type Output = ();
    type Error = String;
    const KIND: u16 = 45_202;
    const IDENTITY: &'static str = "test.remote-shutdown";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 16;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for PendingTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            RUNS.fetch_add(1, Ordering::Release);
            if self.0 {
                let _guard = DropSignal;
                STARTED.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }
}

fn request(pending: bool) -> Bytes {
    Bytes::from(
        postcard::to_allocvec(&RemoteExecuteRequest {
            kind: PendingTask::KIND,
            identity: PendingTask::IDENTITY.to_owned(),
            version: PendingTask::VERSION,
            task_id: TaskId::from_bytes([u8::from(pending); 16]),
            attempt: 0,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            context_deadline_unix_millis: None,
            idempotency_key: None,
            result_limit: 128,
            payload: Bytes::from(postcard::to_allocvec(&PendingTask(pending)).unwrap()),
            affinity: None,
            actor: None,
            attempt_deadline_unix_millis: None,
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn shutdown_drops_remote_work_and_rejects_later_admissions() {
    let _serial = SERIAL.lock().await;
    reset_observers();
    let mut settings = TaskSettings::default();
    settings.remote_running_concurrency = Some(1);
    let service = TaskService::new(settings).unwrap();
    service.register_normal::<PendingTask>().unwrap();
    let executor = service.clone();
    let running =
        tokio::spawn(async move { executor.accept_remote_execution(request(true)).await });
    tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
        .await
        .unwrap();
    // 入站准入不排队：运行位被占时立即 Busy，停机后的新请求得到 Closed。
    let busy = service
        .accept_remote_execution(request(false))
        .await
        .unwrap();
    let busy: RemoteExecuteReply = postcard::from_bytes(&busy).unwrap();
    assert!(
        matches!(busy, RemoteExecuteReply::Rejected(RemoteRejection::Busy)),
        "{busy:?}"
    );

    let _shutdown = service.shutdown_for(Duration::ZERO).await;
    let dropped_at_return = DROPPED.load(Ordering::Acquire);
    let first = running.await.unwrap().unwrap();
    let second = service
        .accept_remote_execution(request(false))
        .await
        .unwrap();
    let first: RemoteExecuteReply = postcard::from_bytes(&first).unwrap();
    let second: RemoteExecuteReply = postcard::from_bytes(&second).unwrap();

    assert!(
        matches!(first, RemoteExecuteReply::Interrupted),
        "{first:?}"
    );
    assert!(
        dropped_at_return
            && RUNS.load(Ordering::Acquire) == 1
            && matches!(
                second,
                RemoteExecuteReply::Rejected(RemoteRejection::Closed)
            ),
        "dropped_at_return={dropped_at_return}, runs={}, waiting_reply={second:?}",
        RUNS.load(Ordering::Acquire),
    );

    DROPPED.store(false, Ordering::Release);
    let detached_service = TaskService::new(TaskSettings::default()).unwrap();
    detached_service.register_normal::<PendingTask>().unwrap();
    let executor = detached_service.clone();
    let caller = tokio::spawn(async move { executor.accept_remote_execution(request(true)).await });
    tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
        .await
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert!(!DROPPED.load(Ordering::Acquire));
    let _ = detached_service.shutdown_for(Duration::ZERO).await;
    assert!(
        DROPPED.load(Ordering::Acquire),
        "caller cancellation must not detach the executor from shutdown"
    );
}

#[tokio::test]
async fn plugin_drain_stops_remote_work_before_business_resources_close() {
    let _serial = SERIAL.lock().await;
    reset_observers();
    let (mut manager, service) = booted_plugin_service(Duration::from_millis(50)).await;
    let executor = service.clone();
    let running =
        tokio::spawn(async move { executor.accept_remote_execution(request(true)).await });
    tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
        .await
        .unwrap();

    let cleanup = manager.shutdown().await;
    let dropped_at_return = DROPPED.load(Ordering::Acquire);
    let reply = running.await.unwrap();
    assert!(
        dropped_at_return,
        "inbound remote work outlived the manager; cleanup={cleanup:?}, reply={reply:?}"
    );
    assert!(CLOSED_AFTER_HANDLER.load(Ordering::Acquire));
}

#[tokio::test]
async fn plugin_drain_stops_local_work_before_business_resources_close() {
    let _serial = SERIAL.lock().await;
    reset_observers();
    let (mut manager, service) = booted_plugin_service(Duration::from_millis(50)).await;
    let running = service
        .submit(
            PendingTask(true),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
        .await
        .unwrap();

    let cleanup = manager.shutdown().await;
    let dropped_at_return = DROPPED.load(Ordering::Acquire);
    let status = running.status().await;
    assert!(
        dropped_at_return,
        "local work outlived the manager; cleanup={cleanup:?}, status={status:?}"
    );
    assert_eq!(RUNS.load(Ordering::Acquire), 1);
    assert!(CLOSED_AFTER_HANDLER.load(Ordering::Acquire));
}

#[tokio::test]
async fn zero_budget_cleanup_joins_local_and_remote_handlers_before_resource_shutdown() {
    let _serial = SERIAL.lock().await;
    for remote in [false, true] {
        reset_observers();
        let (mut manager, service) = booted_plugin_service(Duration::ZERO).await;
        let executor = service.clone();
        let running = tokio::spawn(async move {
            if remote {
                executor
                    .accept_remote_execution(request(true))
                    .await
                    .unwrap();
            } else {
                let handle = executor
                    .submit(
                        PendingTask(true),
                        InstanceTrigger::Now,
                        TaskOptions::new(128).unwrap(),
                    )
                    .await
                    .unwrap();
                let _ = handle.result().await;
            }
        });
        tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
            .await
            .unwrap();
        let cleanup = manager.shutdown().await;
        assert!(
            CLOSED_AFTER_HANDLER.load(Ordering::Acquire),
            "remote={remote}, cleanup={cleanup:?}"
        );
        assert!(DROPPED.load(Ordering::Acquire));
        running.await.unwrap();
        assert_eq!(RUNS.load(Ordering::Acquire), 1);
    }
}

#[tokio::test]
async fn a_timed_out_plugin_drain_leaves_budget_for_later_plugins() {
    let _serial = SERIAL.lock().await;
    reset_observers();
    let mut manager = PluginManager::new();
    manager.register(LaterDrain).unwrap();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.set_shutdown_timeout(Duration::from_secs(2));
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<PendingTask>().unwrap();
    let _running = service
        .submit(
            PendingTask(true),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), STARTED.notified())
        .await
        .unwrap();

    let cleanup = manager.shutdown().await;
    let budget = LATER_DRAIN_BUDGET.lock().unwrap().take();
    // 2s 总窗口：Task 的 drain 留出 1s，自己的 shutdown 再用掉其中至多一半。
    assert!(
        budget.is_some_and(|budget| budget >= Duration::from_millis(400)),
        "budget={budget:?}, cleanup={cleanup:?}"
    );
    assert!(DROPPED.load(Ordering::Acquire));
}
