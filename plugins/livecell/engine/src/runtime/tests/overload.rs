//! 卡住的组件调用与并发 mount 的有界性：期限、放弃计数、名额预留与未连接 page 的保留期。

use super::session::{message as session_message, Subscribed};
use super::support::message;
use super::*;
use crate::{ComponentFuture, Html};
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Plain,
    HangMount,
    GateMount,
    HangEvent,
    HangDrop,
}

#[derive(Clone)]
struct Stuck {
    mode: Mode,
    gate: Arc<Semaphore>,
    mounts: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl Stuck {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            gate: Arc::new(Semaphore::new(0)),
            mounts: Arc::default(),
            drops: Arc::default(),
        }
    }
}

impl LiveComponent for Stuck {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        self.mounts.fetch_add(1, Ordering::SeqCst);
        let mode = self.mode;
        let gate = self.gate.clone();
        Box::pin(async move {
            match mode {
                Mode::HangMount => std::future::pending::<()>().await,
                Mode::GateMount => gate.acquire().await.expect("gate").forget(),
                _ => {}
            }
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        let hang = self.mode == Mode::HangEvent;
        Box::pin(async move {
            if hang {
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("stuck")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.drops.fetch_add(1, Ordering::SeqCst);
        let hang = self.mode == Mode::HangDrop;
        Box::pin(async move {
            if hang {
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }
}

fn runtime_with(limits: LivecellLimits, stuck: &Stuck) -> LivecellRuntime {
    let runtime = LivecellRuntime::try_new(limits).unwrap();
    let factory = stuck.clone();
    runtime.page("/p", move || factory.clone()).unwrap();
    runtime
}

fn age_out(runtime: &LivecellRuntime, mounted: &MountedPage) {
    runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get_mut(&mounted.session)
        .unwrap()
        .pages
        .get_mut(&mounted.page)
        .unwrap()
        .last_seen = Instant::now() - Duration::from_secs(2);
}

#[tokio::test]
async fn a_drop_that_never_returns_is_abandoned_at_its_deadline() {
    let stuck = Stuck::new(Mode::HangDrop);
    let runtime = runtime_with(
        LivecellLimits {
            resume_ttl: Duration::from_secs(1),
            drop_timeout: Duration::from_millis(50),
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let idle = runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    age_out(&runtime, &idle);

    let expired = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, runtime.sweep_expired())
        .await
        .expect("the sweep does not wait on a drop that never returns");
    assert_eq!(expired, 1);
    assert_eq!(stuck.drops.load(Ordering::SeqCst), 1);
    let stats = runtime.stats();
    assert_eq!(stats.retiring_components, 0);
    assert_eq!(stats.drop_timeouts, 1);
}

#[tokio::test]
async fn the_retiring_queue_abandons_components_beyond_its_cap() {
    let stuck = Stuck::new(Mode::Plain);
    let runtime = runtime_with(
        LivecellLimits {
            resume_ttl: Duration::from_secs(1),
            max_retiring_components: 1,
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let first = runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    let second = runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    age_out(&runtime, &first);
    age_out(&runtime, &second);

    assert_eq!(runtime.expire_idle_pages(), 2);
    let stats = runtime.stats();
    assert_eq!(stats.retiring_components, 1);
    assert_eq!(stats.retiring_overflow, 1);
    assert_eq!(stats.pages, 0);
}

#[tokio::test]
async fn a_command_past_its_deadline_retires_the_page_and_answers_busy() {
    let stuck = Stuck::new(Mode::HangEvent);
    let runtime = runtime_with(
        LivecellLimits {
            command_timeout: Duration::from_millis(50),
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/p", None, viewer.clone()).await.unwrap();

    let answered = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        runtime.handle(message(&mounted), &viewer),
    )
    .await
    .expect("a stuck handler is cut off at the command deadline");
    assert_eq!(
        answered,
        Err(RuntimeError::Busy {
            resource: "page command deadline"
        })
    );
    let stats = runtime.stats();
    assert_eq!(stats.command_timeouts, 1);
    assert_eq!(stats.pages, 0);
    assert_eq!(stuck.drops.load(Ordering::SeqCst), 1);

    let mut next = message(&mounted);
    next.event_id = "event-2".to_string();
    assert_eq!(
        runtime.handle(next, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
}

#[tokio::test]
async fn a_mount_past_its_deadline_fails_as_a_retryable_timeout() {
    let stuck = Stuck::new(Mode::HangMount);
    let runtime = runtime_with(
        LivecellLimits {
            command_timeout: Duration::from_millis(50),
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let mounted = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        runtime.mount("/p", None, Viewer::anonymous()),
    )
    .await
    .expect("a stuck mount is cut off at the deadline");
    assert!(matches!(mounted, Err(MountError::Timeout)));
    let stats = runtime.stats();
    assert_eq!(stats.mount_timeouts, 1);
    assert_eq!(stats.pages, 0);
    assert_eq!(stats.retiring_components, 1);
    runtime.sweep_expired().await;
    assert_eq!(stuck.drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn concurrent_mounts_reserve_their_slots_before_running_component_mount() {
    let stuck = Stuck::new(Mode::GateMount);
    let runtime = runtime_with(
        LivecellLimits {
            max_pages: 2,
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let mounts: Vec<_> = (0..4)
        .map(|_| {
            let runtime = runtime.clone();
            tokio::spawn(async move { runtime.mount("/p", None, Viewer::anonymous()).await })
        })
        .collect();
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        stuck.mounts.load(Ordering::SeqCst),
        2,
        "only the reserved slots reach the component"
    );
    assert_eq!(runtime.stats().capacity_rejected, 2);

    stuck.gate.add_permits(2);
    let mut mounted = 0;
    let mut full = 0;
    for mount in mounts {
        match mount.await.unwrap() {
            Ok(_) => mounted += 1,
            Err(MountError::Capacity) => full += 1,
            Err(other) => panic!("unexpected mount error: {other:?}"),
        }
    }
    assert_eq!((mounted, full), (2, 2));
    assert_eq!(runtime.stats().pages, 2);
}

#[tokio::test]
async fn only_a_full_process_scans_leases_on_mount() {
    let stuck = Stuck::new(Mode::Plain);
    let runtime = runtime_with(
        LivecellLimits {
            resume_ttl: Duration::from_secs(1),
            max_pages: 2,
            ..LivecellLimits::default()
        },
        &stuck,
    );
    let idle = runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    age_out(&runtime, &idle);
    runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(runtime.inner.pages.lock().unwrap().contains_key(&idle.page));

    runtime
        .mount("/p", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(!runtime.inner.pages.lock().unwrap().contains_key(&idle.page));
    assert_eq!(runtime.stats().capacity_rejected, 0);
}

#[tokio::test]
async fn a_page_that_never_connected_expires_on_the_shorter_ttl() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        unconnected_ttl: Duration::from_secs(1),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime.page("/p", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let never = runtime.mount("/p", None, viewer.clone()).await.unwrap();
    let once = runtime.mount("/p", None, viewer.clone()).await.unwrap();
    runtime
        .connect(
            session_message(&once, ClientKind::Connect, "connect"),
            &viewer,
        )
        .await
        .unwrap();
    runtime.disconnect(&once.session, &once.page);
    age_out(&runtime, &never);
    age_out(&runtime, &once);

    assert_eq!(runtime.sweep_expired().await, 1);
    let pages = runtime.inner.pages.lock().unwrap();
    assert!(!pages.contains_key(&never.page));
    assert!(
        pages.contains_key(&once.page),
        "a page that connected keeps the full resume window"
    );
}
