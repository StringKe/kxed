use crate::livecell::{handle_detached, remount_detached, CommandTasks};
use kxed_core::plugin::{Plugin, PluginResult, PluginRun, PluginTasks};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, EventCtx, LiveComponent, LiveResult,
    LivecellLimits, LivecellRuntime, MountedPage, QueryCtx, RenderCtx, RenderSink, RuntimeError,
    Viewer, PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Gate {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    runs: Arc<AtomicUsize>,
    query_dropped: Arc<AtomicBool>,
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl LiveComponent for Gate {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(())
    }

    async fn query(&self, _event: ComponentEvent, _ctx: &mut QueryCtx<'_>) -> LiveResult {
        let _flag = DropFlag(self.query_dropped.clone());
        self.entered.notify_one();
        std::future::pending::<()>().await;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("gate");
    }
}

/// 从真实 plugin lifecycle 取一份 PluginTasks：命令 task 与生产路径登记进同一种 task group。
pub(super) struct TaskScope;

impl Plugin for TaskScope {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(ctx.tasks()?)?;
        Ok(())
    }
}

async fn managed() -> (RunningPluginHarness, CommandTasks) {
    let running = PluginHarness::new().plugin(TaskScope).boot().await.unwrap();
    let tasks = running.require_state::<PluginTasks>().unwrap();
    (running, CommandTasks::installed(tasks.as_ref().clone()))
}

fn command(mounted: &MountedPage, kind: ClientKind, event_id: &str) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: event_id.to_string(),
        kind,
        target: "go".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "go".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
        last_applied_seq: None,
    }
}

async fn gate_page() -> (LivecellRuntime, Gate, MountedPage) {
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    let gate = Gate::default();
    let factory = gate.clone();
    runtime.page("/gate", move || factory.clone()).unwrap();
    let mounted = runtime
        .mount("/gate", None, Viewer::anonymous())
        .await
        .unwrap();
    (runtime, gate, mounted)
}

#[tokio::test]
async fn a_caller_dropped_mid_event_does_not_make_the_replay_run_the_handler_again() {
    let (mut running, commands) = managed().await;
    let (runtime, gate, mounted) = gate_page().await;
    let viewer = Viewer::anonymous();
    let message = runtime
        .check_command(command(&mounted, ClientKind::Event, "once"))
        .unwrap();

    let first = handle_detached(&runtime, &commands, message.clone(), &viewer);
    tokio::select! {
        result = first => panic!("the handler must stay parked on the gate: {result:?}"),
        () = gate.entered.notified() => {}
    }
    gate.release.notify_one();
    let replay = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        handle_detached(&runtime, &commands, message, &viewer),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(gate.runs.load(Ordering::SeqCst), 1);
    assert_eq!(replay.response.error, None);
    assert_eq!(replay.response.revision, mounted.revision + 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_dropped_query_is_cancelled_with_its_caller_and_frees_the_page_lock() {
    let (mut running, commands) = managed().await;
    let (runtime, gate, mounted) = gate_page().await;
    let viewer = Viewer::anonymous();
    let query = runtime
        .check_command(command(&mounted, ClientKind::Query, "read"))
        .unwrap();

    let pending = handle_detached(&runtime, &commands, query, &viewer);
    tokio::select! {
        result = pending => panic!("the query must stay parked: {result:?}"),
        () = gate.entered.notified() => {}
    }
    assert!(gate.query_dropped.load(Ordering::SeqCst));

    gate.release.notify_one();
    let event = runtime
        .check_command(command(&mounted, ClientKind::Event, "after"))
        .unwrap();
    let response = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        handle_detached(&runtime, &commands, event, &viewer),
    )
    .await
    .expect("the cancelled query no longer holds the page lock")
    .unwrap();
    assert_eq!(response.response.error, None);
    running.shutdown().await.unwrap();
}

/// 停机窗口耗尽时中止的命令可能已写出副作用：不能回表示执行前被拒的 Busy。
#[tokio::test]
async fn a_command_aborted_by_shutdown_is_not_reported_as_rejected() {
    let mut running = PluginHarness::new()
        .shutdown_timeout(Duration::from_millis(300))
        .plugin(TaskScope)
        .boot()
        .await
        .unwrap();
    let tasks = running.require_state::<PluginTasks>().unwrap();
    let commands = CommandTasks::installed(tasks.as_ref().clone());
    let (runtime, gate, mounted) = gate_page().await;
    let message = runtime
        .check_command(command(&mounted, ClientKind::Event, "cut"))
        .unwrap();
    let pending = tokio::spawn(async move {
        handle_detached(&runtime, &commands, message, &Viewer::anonymous()).await
    });
    gate.entered.notified().await;

    let _ = running.shutdown().await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, pending)
        .await
        .expect("the aborted command answers its caller")
        .unwrap();

    assert_eq!(outcome, Err(RuntimeError::Interrupted));
}

/// task group 已停止接纳时命令在执行前回 Busy，与 page 队列满载计入同一指标。
#[tokio::test]
async fn a_command_refused_by_the_task_group_counts_as_busy() {
    let (mut running, commands) = managed().await;
    let (runtime, _gate, mounted) = gate_page().await;
    running.shutdown().await.unwrap();
    let message = runtime
        .check_command(command(&mounted, ClientKind::Event, "late"))
        .unwrap();
    let outcome = handle_detached(&runtime, &commands, message, &Viewer::anonymous()).await;

    assert_eq!(
        outcome,
        Err(RuntimeError::Busy {
            resource: "plugin task group"
        })
    );
    assert_eq!(runtime.metrics_snapshot().command_busy_reject_total, 1);
}

#[derive(Clone, Default)]
struct SlowDrop {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    finished: Arc<AtomicUsize>,
}

impl LiveComponent for SlowDrop {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.entered.notify_one();
        self.release.notified().await;
        self.finished.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("slow");
    }
}

/// 调用方在重挂摘除被替换 page 的 `drop_component` 中途断开：释放照常跑完，同一 event_id 重放拿到原结果。
#[tokio::test]
async fn a_caller_dropped_while_remount_retires_the_old_page_still_finishes_the_drop() {
    let (mut running, commands) = managed().await;
    let runtime = LivecellRuntime::with_limits(LivecellLimits::default()).unwrap();
    runtime.set_recovery_enabled(true);
    let component = SlowDrop::default();
    let factory = component.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::anonymous();
    let origin = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    let mut message = command(&origin, ClientKind::Remount, "again");
    message.target = "/slow".to_string();
    message.revision = 0;
    message.calls.clear();
    let session = Some(origin.session.as_str());

    let locale = runtime.default_locale();
    let first = remount_detached(
        &runtime,
        &commands,
        message.clone(),
        &viewer,
        session,
        locale.clone(),
    );
    tokio::select! {
        result = first => panic!("the old component's drop must stay parked: {result:?}"),
        () = component.entered.notified() => {}
    }
    component.release.notify_one();
    let finished = async {
        while component.finished.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, finished)
        .await
        .expect("the retiring drop runs to completion without its caller");
    let replay = remount_detached(&runtime, &commands, message, &viewer, session, locale)
        .await
        .unwrap();

    assert_eq!(replay.response.error, None);
    assert_eq!(component.finished.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}
