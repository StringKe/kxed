//! 组件调用途中被期限或调用方取消时，组件都经释放队列拿到 `drop_component`，page 不停在半摘除状态。

use super::support::message;
use super::*;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Stall {
    Idle,
    Mount,
    Drop,
    EventAndDrop,
}

#[derive(Clone)]
struct Probe {
    stall: Stall,
    mounts: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl Probe {
    fn new(stall: Stall) -> Self {
        Self {
            stall,
            mounts: Arc::default(),
            drops: Arc::default(),
        }
    }
}

impl LiveComponent for Probe {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        self.mounts.fetch_add(1, Ordering::SeqCst);
        if self.stall == Stall::Mount {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        if self.stall == Stall::EventAndDrop {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        "probe"
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.drops.fetch_add(1, Ordering::SeqCst);
        if matches!(self.stall, Stall::Drop | Stall::EventAndDrop) {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

fn register(runtime: &LivecellRuntime, path: &str, probe: &Probe) {
    let factory = probe.clone();
    runtime.page(path, move || factory.clone()).unwrap();
}

#[tokio::test]
async fn a_navigation_mount_past_the_deadline_is_judged_by_the_mount_itself() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: Duration::from_millis(50),
        ..LivecellLimits::default()
    })
    .unwrap();
    let home = Probe::new(Stall::Idle);
    let slow = Probe::new(Stall::Mount);
    register(&runtime, "/home", &home);
    register(&runtime, "/slow", &slow);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/home", None, viewer.clone()).await.unwrap();

    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.event_id = "nav-1".to_string();
    navigate.target = "/slow".to_string();
    navigate.calls.clear();
    let answered = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        runtime.handle(navigate, &viewer),
    )
    .await
    .expect("the navigation mount is cut off at the command deadline");
    assert_eq!(answered, Err(RuntimeError::Navigation(MountError::Timeout)));
    let stats = runtime.metrics_snapshot();
    assert_eq!(
        (stats.mount_timeout_total, stats.command_timeout_total),
        (1, 0)
    );
    assert_eq!(stats.retiring_components, 1);
    assert!(
        runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&mounted.page),
        "the old page stays live when the target mount times out"
    );
    assert_eq!(home.drops.load(Ordering::SeqCst), 0);

    runtime.sweep_expired().await;
    assert_eq!(slow.drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_navigation_whose_old_drop_outlives_the_deadline_still_returns_the_new_page() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: Duration::from_millis(200),
        ..LivecellLimits::default()
    })
    .unwrap();
    let home = Probe::new(Stall::Drop);
    let next = Probe::new(Stall::Idle);
    register(&runtime, "/home", &home);
    register(&runtime, "/next", &next);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/home", None, viewer.clone()).await.unwrap();

    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.event_id = "nav-1".to_string();
    navigate.target = "/next".to_string();
    navigate.calls.clear();
    let response = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        runtime.handle(navigate, &viewer),
    )
    .await
    .expect("the stalled old drop is cut off at the command deadline")
    .expect("the navigation answers with the new page");
    assert_ne!(response.page, mounted.page);
    assert!(
        response.error.is_some(),
        "the unfinished drop is reported as a finalization error"
    );
    assert!(
        runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&response.page)
    );
    assert!(
        !runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&mounted.page)
    );
    let stats = runtime.metrics_snapshot();
    assert_eq!((stats.pages, stats.command_timeout_total), (1, 0));
    assert_eq!(
        stats.retiring_components, 1,
        "the old component waits in the retiring queue"
    );
    assert_eq!(home.drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_command_past_its_deadline_hands_a_stalled_drop_to_the_retiring_queue() {
    let limit = Duration::from_millis(100);
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: limit,
        drop_timeout: Duration::from_secs(5),
        ..LivecellLimits::default()
    })
    .unwrap();
    let probe = Probe::new(Stall::EventAndDrop);
    register(&runtime, "/p", &probe);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/p", None, viewer.clone()).await.unwrap();

    let answered = tokio::time::timeout(
        limit + Duration::from_millis(600),
        runtime.handle(message(&mounted), &viewer),
    )
    .await
    .expect("the answer does not wait on drop_component past the command deadline");
    assert_eq!(
        answered,
        Err(RuntimeError::Busy {
            resource: "page command deadline"
        })
    );
    assert_eq!(probe.drops.load(Ordering::SeqCst), 1);
    let stats = runtime.metrics_snapshot();
    assert_eq!((stats.pages, stats.command_timeout_total), (0, 1));
    assert_eq!(
        stats.retiring_components, 1,
        "the stalled component waits in the retiring queue"
    );
}

#[tokio::test]
async fn a_cancelled_retire_requeues_the_component_and_clears_the_session_entry() {
    let probe = Probe::new(Stall::Drop);
    let runtime = LivecellRuntime::default();
    register(&runtime, "/p", &probe);
    let mounted = runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();

    let cancelled =
        tokio::time::timeout(Duration::from_millis(50), runtime.drop_page(&mounted.page)).await;
    assert!(cancelled.is_err(), "the stalled drop outlives the caller");
    assert_eq!(probe.drops.load(Ordering::SeqCst), 1);
    assert!(
        !runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&mounted.page)
    );
    assert!(
        runtime
            .inner
            .sessions
            .read()
            .unwrap()
            .get(&mounted.session)
            .is_none_or(|session| !session.pages.contains_key(&mounted.page))
    );
    assert_eq!(
        runtime.metrics_snapshot().retiring_components,
        1,
        "the component returns to the retiring queue"
    );
}

#[tokio::test]
async fn a_first_mount_cancelled_by_its_caller_hands_the_component_to_the_retiring_queue() {
    let probe = Probe::new(Stall::Mount);
    let runtime = LivecellRuntime::default();
    register(&runtime, "/p", &probe);
    let mounting = {
        let runtime = runtime.clone();
        tokio::spawn(async move { runtime.mount("/p", None, Viewer::anonymous()).await })
    };
    while probe.mounts.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    mounting.abort();
    assert!(mounting.await.is_err_and(|error| error.is_cancelled()));

    let stats = runtime.metrics_snapshot();
    assert_eq!((stats.pages, stats.retiring_components), (0, 1));
    runtime.sweep_expired().await;
    assert_eq!(probe.drops.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.metrics_snapshot().retiring_components, 0);
}
