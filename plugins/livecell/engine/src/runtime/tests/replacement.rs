use super::*;
use crate::{ComponentCall, ComponentFuture};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::watch;

/// 起点页：`go` 在事件里导航到慢页。
struct Origin;

impl LiveComponent for Origin {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target == "go" {
                context.navigate("/slow");
            }
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("origin")
    }
}

/// mount 在闸门打开前一直挂起，用来把并发请求卡在同一个时间窗里。
struct Slow {
    gate: watch::Receiver<bool>,
    entered: Arc<AtomicUsize>,
}

impl LiveComponent for Slow {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.entered.fetch_add(1, Ordering::AcqRel);
        Box::pin(async move {
            let _ = self.gate.wait_for(|open| *open).await;
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("slow")
    }
}

struct Fixture {
    runtime: LivecellRuntime,
    open: watch::Sender<bool>,
    entered: Arc<AtomicUsize>,
}

fn fixture(limits: LivecellLimits) -> Fixture {
    let runtime = LivecellRuntime::try_new(limits).unwrap();
    let (open, gate) = watch::channel(false);
    let entered = Arc::new(AtomicUsize::new(0));
    let probe = entered.clone();
    runtime.page("/origin", || Origin).unwrap();
    runtime
        .page("/slow", move || Slow {
            gate: gate.clone(),
            entered: probe.clone(),
        })
        .unwrap();
    Fixture {
        runtime,
        open,
        entered,
    }
}

fn command(mounted: &MountedPage, kind: ClientKind, event_id: &str) -> ClientMessage {
    let calls = if kind == ClientKind::Event {
        vec![ComponentCall {
            method: "go".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }]
    } else {
        Vec::new()
    };
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: 0,
        event_id: event_id.to_string(),
        kind,
        target: if kind == ClientKind::Event {
            "go"
        } else {
            "/slow"
        }
        .to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls,
    }
}

async fn settle() {
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}

fn spawn_handle(
    runtime: &LivecellRuntime,
    message: ClientMessage,
    viewer: &Viewer,
) -> tokio::task::JoinHandle<Result<ServerMessage, RuntimeError>> {
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    tokio::spawn(async move { runtime.handle(message, &viewer).await })
}

#[tokio::test]
async fn concurrent_navigations_from_one_page_replace_it_only_once() {
    let fixture = fixture(LivecellLimits {
        max_pages: 1,
        max_pages_per_session: 1,
        ..LivecellLimits::default()
    });
    let runtime = &fixture.runtime;
    let viewer = Viewer::anonymous();
    let origin = runtime
        .mount("/origin", None, viewer.clone())
        .await
        .unwrap();
    let first = spawn_handle(
        runtime,
        command(&origin, ClientKind::Navigate, "n1"),
        &viewer,
    );
    let second = spawn_handle(
        runtime,
        command(&origin, ClientKind::Navigate, "n2"),
        &viewer,
    );
    settle().await;
    fixture.open.send(true).unwrap();
    let first = first.await.unwrap();
    let second = second.await.unwrap();
    assert!(first.is_ok_and(|response| response.error.is_none()));
    assert_eq!(second, Err(RuntimeError::PageNotFound));
    assert_eq!(fixture.entered.load(Ordering::Acquire), 1);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_remounts_of_one_page_share_a_single_capacity_exemption() {
    let fixture = fixture(LivecellLimits {
        max_pages: 1,
        ..LivecellLimits::default()
    });
    let runtime = &fixture.runtime;
    runtime.recovery(true);
    let viewer = Viewer::anonymous();
    let origin = runtime
        .mount("/origin", None, viewer.clone())
        .await
        .unwrap();
    let remount = |event_id: &str| {
        let runtime = runtime.clone();
        let viewer = viewer.clone();
        let session = origin.session.clone();
        let mut message = command(&origin, ClientKind::Remount, event_id);
        message.kind = ClientKind::Remount;
        tokio::spawn(async move { runtime.remount(message, &viewer, Some(&session)).await })
    };
    let first = remount("r1");
    let second = remount("r2");
    settle().await;
    fixture.open.send(true).unwrap();
    let outcomes = [first.await.unwrap(), second.await.unwrap()];
    assert_eq!(outcomes.iter().filter(|outcome| outcome.is_ok()).count(), 1);
    assert!(outcomes
        .iter()
        .any(|outcome| matches!(outcome, Err(RuntimeError::Navigation(MountError::Capacity)))));
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_replayed_event_navigation_waits_for_and_returns_the_original_outcome() {
    let fixture = fixture(LivecellLimits::default());
    let runtime = &fixture.runtime;
    let viewer = Viewer::anonymous();
    let origin = runtime
        .mount("/origin", None, viewer.clone())
        .await
        .unwrap();
    let message = command(&origin, ClientKind::Event, "go-1");
    let original = spawn_handle(runtime, message.clone(), &viewer);
    settle().await;
    assert_eq!(fixture.entered.load(Ordering::Acquire), 1);
    let replay = spawn_handle(runtime, message, &viewer);
    settle().await;
    fixture.open.send(true).unwrap();
    let original = original.await.unwrap().unwrap();
    assert_ne!(original.page, origin.page);
    assert_eq!(replay.await.unwrap(), Ok(original));
    assert_eq!(fixture.entered.load(Ordering::Acquire), 1);
    assert_eq!(runtime.inner.pages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_replayed_drop_queued_behind_the_original_returns_the_same_outcome() {
    let fixture = fixture(LivecellLimits::default());
    let runtime = &fixture.runtime;
    let viewer = Viewer::anonymous();
    let origin = runtime
        .mount("/origin", None, viewer.clone())
        .await
        .unwrap();
    let page = runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .get(&origin.page)
        .unwrap()
        .clone();
    let busy = page.lock().await;
    let message = command(&origin, ClientKind::Drop, "drop-1");
    let original = spawn_handle(runtime, message.clone(), &viewer);
    settle().await;
    let replay = spawn_handle(runtime, message, &viewer);
    settle().await;
    drop(busy);
    let original = original.await.unwrap().unwrap();
    assert_eq!(replay.await.unwrap(), Ok(original));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
}
