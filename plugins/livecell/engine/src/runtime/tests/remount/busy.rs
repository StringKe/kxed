use super::super::*;
use super::support::remount_message;
use crate::ClientKind;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Parked {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl LiveComponent for Parked {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut crate::EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        Box::pin(async move {
            self.entered.notify_one();
            self.release.notified().await;
            Ok(())
        })
    }

    fn render(&self, _context: crate::RenderContext<'_>) -> crate::Html {
        crate::Html::text("parked")
    }
}

struct DroppedSignal(Arc<Notify>);

impl Drop for DroppedSignal {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

#[derive(Clone, Default)]
struct StuckFirstDrop {
    parked: Parked,
    dropping: Arc<Notify>,
    cancelled: Arc<Notify>,
    stuck: bool,
}

impl LiveComponent for StuckFirstDrop {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut crate::EventContext<'_>,
    ) -> crate::ComponentFuture<'a> {
        self.parked.event(event, context)
    }

    fn render(&self, context: crate::RenderContext<'_>) -> crate::Html {
        self.parked.render(context)
    }

    fn drop_component<'a>(&'a mut self) -> crate::ComponentFuture<'a> {
        let (stuck, dropping) = (self.stuck, self.dropping.clone());
        let cancelled = stuck.then(|| DroppedSignal(self.cancelled.clone()));
        Box::pin(async move {
            let _cancelled = cancelled;
            if stuck {
                dropping.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }
}

fn slow_event(old: &MountedPage) -> crate::ClientMessage {
    crate::ClientMessage {
        version: crate::PROTOCOL_VERSION,
        connection: old.connection.clone(),
        page: old.page.clone(),
        guard: None,
        csrf: old.csrf.clone(),
        revision: old.revision,
        event_id: "slow".to_string(),
        kind: ClientKind::Event,
        target: "go".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![crate::ComponentCall {
            method: "go".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    }
}

#[tokio::test]
async fn a_remount_that_finds_the_old_page_busy_retires_it_once_the_command_ends() {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    let parked = Parked::default();
    let factory = parked.clone();
    runtime.page("/parked", move || factory.clone()).unwrap();
    let viewer = Viewer::anonymous();
    let old = runtime
        .mount("/parked", None, viewer.clone())
        .await
        .unwrap();
    let event = slow_event(&old);
    let (handling, entered) = (runtime.clone(), parked.entered.clone());
    let command = tokio::spawn({
        let viewer = viewer.clone();
        async move { handling.handle(event, &viewer).await }
    });
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, entered.notified())
        .await
        .expect("the command reaches the component");

    let remount = remount_message(&old.page, old.revision, "r1", "/parked", Vec::new());
    let remounted = runtime
        .remount(remount, &viewer, Some(&old.session))
        .await
        .unwrap();
    assert_ne!(remounted.response.page, old.page);
    assert_eq!(runtime.stats().pages, 2);

    parked.release.notify_one();
    let _ = command.await.unwrap();
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while runtime.stats().pages != 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the old page outlived its command"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 重挂撞上执行中的旧页，命令结束后延后摘除旧页，返回时旧页已卡在 `drop_component` 里。
async fn old_page_stuck_in_a_deferred_drop(
    drop_timeout: Duration,
) -> (LivecellRuntime, StuckFirstDrop) {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        drop_timeout,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.recovery(true);
    let template = StuckFirstDrop::default();
    let built = Arc::new(AtomicUsize::new(0));
    let factory = template.clone();
    runtime
        .page("/stuck", move || StuckFirstDrop {
            stuck: built.fetch_add(1, Ordering::AcqRel) == 0,
            ..factory.clone()
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let old = runtime.mount("/stuck", None, viewer.clone()).await.unwrap();
    let command = tokio::spawn({
        let (handling, event, viewer) = (runtime.clone(), slow_event(&old), viewer.clone());
        async move { handling.handle(event, &viewer).await }
    });
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        template.parked.entered.notified(),
    )
    .await
    .expect("the command reaches the component");
    let remount = remount_message(&old.page, old.revision, "r1", "/stuck", Vec::new());
    runtime
        .remount(remount, &viewer, Some(&old.session))
        .await
        .unwrap();

    template.parked.release.notify_one();
    let _ = command.await.unwrap();
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        template.dropping.notified(),
    )
    .await
    .expect("the old page reaches drop_component after its command");
    (runtime, template)
}

#[tokio::test]
async fn shutdown_waits_for_an_old_page_retired_after_its_command() {
    let (runtime, _template) = old_page_stuck_in_a_deferred_drop(Duration::from_millis(100)).await;
    runtime.shutdown().await.unwrap();
    let stats = runtime.stats();
    assert_eq!(
        stats.drop_timeouts, 1,
        "shutdown returned before the old page's drop_component ran out its drop_timeout"
    );
    assert_eq!(stats.pages, 0);
}

#[tokio::test(start_paused = true)]
async fn the_window_end_cancels_an_old_page_still_in_its_deferred_drop() {
    let (runtime, template) = old_page_stuck_in_a_deferred_drop(Duration::from_secs(30)).await;

    runtime
        .shutdown_until(std::future::ready(()))
        .await
        .unwrap();
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        template.cancelled.notified(),
    )
    .await
    .expect("the deferred drop_component kept running after the shutdown window");
}

#[tokio::test]
async fn a_busy_old_page_that_outlasts_the_lock_wait_is_counted_and_kept() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        command_timeout: Duration::from_millis(50),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.recovery(true);
    let factory = Parked::default();
    runtime.page("/parked", move || factory.clone()).unwrap();
    let viewer = Viewer::anonymous();
    let old = runtime
        .mount("/parked", None, viewer.clone())
        .await
        .unwrap();
    let cell = runtime.inner.pages.lock().unwrap()[&old.page].clone();
    let held = cell.lock().await;

    let remount = remount_message(&old.page, old.revision, "r1", "/parked", Vec::new());
    runtime
        .remount(remount, &viewer, Some(&old.session))
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while runtime.stats().command_lock_timeouts != 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the abandoned lock wait was not counted"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(held);
    assert_eq!(
        runtime.stats().pages,
        2,
        "the old page stays until resume_ttl"
    );
}
