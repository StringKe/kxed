use super::*;
use crate::RenderSink;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore};

#[derive(Clone)]
struct SlowDrop {
    mounts: Arc<AtomicUsize>,
    entered: Arc<Notify>,
    release: Arc<Semaphore>,
    drops: Arc<AtomicUsize>,
}

impl SlowDrop {
    fn new() -> Self {
        Self {
            mounts: Arc::default(),
            entered: Arc::new(Notify::new()),
            release: Arc::new(Semaphore::new(0)),
            drops: Arc::default(),
        }
    }
}

impl LiveComponent for SlowDrop {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        self.mounts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("slow drop");
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.entered.notify_one();
        self.release
            .acquire()
            .await
            .expect("release semaphore")
            .forget();
        self.drops.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn age_out(runtime: &LivecellRuntime, mounted: &MountedPage) {
    runtime
        .inner
        .sessions
        .read()
        .unwrap()
        .get(&mounted.session)
        .unwrap()
        .pages
        .get(&mounted.page)
        .unwrap()
        .touch_last_seen(Instant::now() - Duration::from_secs(2));
}

#[tokio::test]
async fn an_expired_page_is_released_even_when_the_releasing_sweep_is_cancelled() {
    // 满载时 mount 才扫描过期 page：max_pages = 1 让第二次 mount 走这条回收路径。
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        max_pages: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = SlowDrop::new();
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    let idle = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    age_out(&runtime, &idle);

    // mount 只同步摘除过期 page，不等一个卡住的 drop_component。
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        runtime.mount("/slow", None, viewer.clone()),
    )
    .await
    .expect("mount does not wait on expired drops")
    .unwrap();
    assert!(!runtime.inner.pages.read().unwrap().contains_key(&idle.page));
    assert_eq!(runtime.metrics_snapshot().retiring_components, 1);

    tokio::select! {
        _ = runtime.sweep_expired() => panic!("the drop must stay parked on the release gate"),
        () = slow.entered.notified() => {}
    }
    assert_eq!(slow.drops.load(Ordering::SeqCst), 0);
    assert_eq!(runtime.metrics_snapshot().retiring_components, 1);

    slow.release.add_permits(1);
    runtime.sweep_expired().await;
    assert_eq!(slow.drops.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.metrics_snapshot().retiring_components, 0);
}

#[tokio::test]
async fn a_retiring_drop_discarded_before_its_first_poll_requeues_the_component() {
    let runtime = LivecellRuntime::default();
    let slow = SlowDrop::new();
    runtime
        .inner
        .queue_retiring("p".to_string(), ComponentBox::new(slow.clone()));
    let job = runtime
        .inner
        .take_retiring()
        .pop()
        .expect("queued component");
    assert_eq!(runtime.metrics_snapshot().retiring_components, 0);

    drop(crate::runtime::retiring::drop_one(&runtime.inner, job));
    assert_eq!(runtime.metrics_snapshot().retiring_components, 1);

    slow.release.add_permits(1);
    runtime.sweep_expired().await;
    assert_eq!(slow.drops.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.metrics_snapshot().retiring_components, 0);
}

#[tokio::test]
async fn shutdown_releases_components_still_waiting_in_the_retiring_queue() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        resume_idle_timeout: Duration::from_secs(1),
        max_pages: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = SlowDrop::new();
    slow.release.add_permits(2);
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    let idle = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    age_out(&runtime, &idle);
    runtime.mount("/slow", None, viewer).await.unwrap();
    assert_eq!(runtime.metrics_snapshot().retiring_components, 1);

    runtime.shutdown().await.unwrap();
    assert_eq!(slow.drops.load(Ordering::SeqCst), 2);
    assert_eq!(runtime.metrics_snapshot().retiring_components, 0);
}

#[tokio::test]
async fn a_full_process_rejects_a_mount_before_the_component_mount_runs() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pages: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = SlowDrop::new();
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    assert_eq!(slow.mounts.load(Ordering::SeqCst), 1);

    assert!(matches!(
        runtime.mount("/slow", None, viewer).await,
        Err(MountError::Capacity)
    ));
    assert_eq!(slow.mounts.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.metrics_snapshot().mount_capacity_reject_total, 1);
}
