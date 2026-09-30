use crate::{handle_detached, CommandTasks};
use kxed_core::plugin::{Plugin, PluginFuture, PluginStart, PluginTasks};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ClientKind, ClientMessage, ComponentCall, ComponentEvent, ComponentFuture, EventContext, Html,
    LiveComponent, LivecellLimits, LivecellRuntime, MountedPage, QueryContext, RenderContext,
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
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(())
        })
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        _context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        let flag = DropFlag(self.query_dropped.clone());
        Box::pin(async move {
            let _flag = flag;
            self.entered.notify_one();
            std::future::pending::<()>().await;
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("gate")
    }
}

/// 从真实 plugin lifecycle 取一份 PluginTasks：命令 task 与生产路径登记进同一种 task group。
struct TaskScope;

impl Plugin for TaskScope {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        })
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
    }
}

async fn gate_page() -> (LivecellRuntime, Gate, MountedPage) {
    let runtime = LivecellRuntime::try_new(LivecellLimits::default()).unwrap();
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
    let message = command(&mounted, ClientKind::Event, "once");

    let first = handle_detached(&runtime, &commands, message.clone(), &viewer);
    tokio::select! {
        result = first => panic!("the handler must stay parked on the gate: {result:?}"),
        () = gate.entered.notified() => {}
    }
    gate.release.notify_one();
    let replay = tokio::time::timeout(
        Duration::from_secs(5),
        handle_detached(&runtime, &commands, message, &viewer),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(gate.runs.load(Ordering::SeqCst), 1);
    assert_eq!(replay.error, None);
    assert_eq!(replay.revision, mounted.revision + 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_dropped_query_is_cancelled_with_its_caller_and_frees_the_page_lock() {
    let (mut running, commands) = managed().await;
    let (runtime, gate, mounted) = gate_page().await;
    let viewer = Viewer::anonymous();
    let query = command(&mounted, ClientKind::Query, "read");

    let pending = handle_detached(&runtime, &commands, query, &viewer);
    tokio::select! {
        result = pending => panic!("the query must stay parked: {result:?}"),
        () = gate.entered.notified() => {}
    }
    assert!(gate.query_dropped.load(Ordering::SeqCst));

    gate.release.notify_one();
    let event = command(&mounted, ClientKind::Event, "after");
    let response = tokio::time::timeout(
        Duration::from_secs(5),
        handle_detached(&runtime, &commands, event, &viewer),
    )
    .await
    .expect("the cancelled query no longer holds the page lock")
    .unwrap();
    assert_eq!(response.error, None);
    running.shutdown().await.unwrap();
}
