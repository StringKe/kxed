use super::session::message;
use super::*;
use crate::RenderSink;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;
use tokio::sync::{Notify, Semaphore};

#[derive(Clone)]
struct Slow {
    entered: Arc<Notify>,
    release: Arc<Semaphore>,
}

impl LiveComponent for Slow {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        self.entered.notify_one();
        self.release
            .acquire()
            .await
            .expect("release semaphore")
            .forget();
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped("slow");
    }
}

fn event(mounted: &MountedPage, id: &str) -> ClientMessage {
    let mut event = message(mounted, ClientKind::Event, "go");
    event.event_id = id.to_string();
    event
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
async fn a_slow_page_rejects_commands_beyond_its_queue_before_waiting_on_the_page_lock() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_queued_commands_per_page: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = Slow {
        entered: Arc::new(Notify::new()),
        release: Arc::new(Semaphore::new(0)),
    };
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/slow", None, viewer.clone()).await.unwrap();

    let running = spawn_handle(&runtime, event(&mounted, "running"), &viewer);
    slow.entered.notified().await;
    let queued = spawn_handle(&runtime, event(&mounted, "queued"), &viewer);
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }

    let rejected = tokio::time::timeout(
        EVENT_LIMIT,
        runtime.handle(event(&mounted, "rejected"), &viewer),
    )
    .await
    .expect("a full queue answers without waiting on the page lock");
    assert_eq!(
        rejected,
        Err(RuntimeError::Busy {
            resource: "page command queue"
        })
    );
    assert_eq!(runtime.metrics_snapshot().command_busy_reject_total, 1);

    let mut forged = event(&mounted, "forged");
    forged.csrf = "forged".to_string();
    let forged = tokio::time::timeout(EVENT_LIMIT, runtime.handle(forged, &viewer))
        .await
        .expect("a forged command is refused without waiting on the page lock");
    assert_eq!(forged, Err(RuntimeError::Unauthorized));
    assert_eq!(runtime.metrics_snapshot().command_busy_reject_total, 1);

    slow.release.add_permits(1);
    assert!(running.await.unwrap().is_ok());
    assert!(matches!(
        queued.await.unwrap(),
        Err(RuntimeError::Revision { .. })
    ));

    let mut next = event(&mounted, "next");
    next.revision = mounted.revision + 1;
    slow.release.add_permits(1);
    let next = tokio::time::timeout(EVENT_LIMIT, runtime.handle(next, &viewer))
        .await
        .expect("released queue slots admit the next command");
    assert!(next.is_ok(), "{next:?}");
}

#[tokio::test]
async fn a_session_at_its_command_quota_is_busy_while_another_session_is_admitted() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_queued_commands_per_session: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = Slow {
        entered: Arc::new(Notify::new()),
        release: Arc::new(Semaphore::new(0)),
    };
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    let first = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    let session = Some(first.session.as_str());
    let second = runtime
        .mount_in_session("/slow", None, viewer.clone(), session)
        .await
        .unwrap();
    let third = runtime
        .mount_in_session("/slow", None, viewer.clone(), session)
        .await
        .unwrap();
    let other = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    assert_ne!(other.session, first.session);

    let mut parked = Vec::new();
    for page in [&first, &second] {
        parked.push(spawn_handle(&runtime, event(page, "parked"), &viewer));
        slow.entered.notified().await;
    }
    let rejected = tokio::time::timeout(
        EVENT_LIMIT,
        runtime.handle(event(&third, "retried"), &viewer),
    )
    .await
    .expect("a full session queue answers without waiting on any page lock");
    assert_eq!(
        rejected,
        Err(RuntimeError::Busy {
            resource: "session command queue"
        })
    );
    assert_eq!(runtime.metrics_snapshot().command_busy_reject_total, 1);

    parked.push(spawn_handle(&runtime, event(&other, "admitted"), &viewer));
    tokio::time::timeout(EVENT_LIMIT, slow.entered.notified())
        .await
        .expect("another session's command reaches its handler");

    slow.release.add_permits(4);
    for handle in parked {
        let response = handle.await.unwrap();
        assert!(response.is_ok(), "{response:?}");
    }
    let retried = tokio::time::timeout(
        EVENT_LIMIT,
        runtime.handle(event(&third, "retried"), &viewer),
    )
    .await
    .expect("finished commands return their session queue slots");
    assert!(retried.is_ok(), "{retried:?}");
}

#[tokio::test]
async fn a_command_that_waits_past_the_deadline_for_the_page_lock_is_counted_apart() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: Duration::from_millis(50),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/slow", || Slow {
            entered: Arc::new(Notify::new()),
            release: Arc::new(Semaphore::new(0)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    let cell = runtime.inner.pages.read().unwrap()[&mounted.page].clone();
    let held = cell.lock().await;

    let answered = runtime.handle(event(&mounted, "waiting"), &viewer).await;
    assert_eq!(
        answered,
        Err(RuntimeError::Busy {
            resource: "page command deadline"
        })
    );
    let stats = runtime.metrics_snapshot();
    assert_eq!(
        (
            stats.command_lock_timeout_total,
            stats.command_timeout_total
        ),
        (1, 0)
    );
    assert_eq!(
        stats.pages, 1,
        "waiting for the lock does not retire the page"
    );
    drop(held);
}

#[tokio::test(start_paused = true)]
async fn a_command_queued_behind_a_slow_one_is_busy_without_running_and_keeps_the_page() {
    let limit = Duration::from_secs(1);
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: limit,
        ..LivecellLimits::default()
    })
    .unwrap();
    let slow = Slow {
        entered: Arc::new(Notify::new()),
        release: Arc::new(Semaphore::new(0)),
    };
    let factory = slow.clone();
    runtime.page("/slow", move || factory.clone()).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/slow", None, viewer.clone()).await.unwrap();

    let running = spawn_handle(&runtime, event(&mounted, "running"), &viewer);
    slow.entered.notified().await;
    let mut queued = event(&mounted, "queued");
    queued.revision = mounted.revision + 1;
    let waiting = spawn_handle(&runtime, queued.clone(), &viewer);
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
    tokio::time::sleep(limit * 3 / 5).await;
    slow.release.add_permits(2);
    assert!(running.await.unwrap().is_ok());
    assert_eq!(
        waiting.await.unwrap(),
        Err(RuntimeError::Busy {
            resource: "page command deadline"
        })
    );
    let stats = runtime.metrics_snapshot();
    assert_eq!(
        (
            stats.command_lock_timeout_total,
            stats.command_timeout_total
        ),
        (1, 0)
    );
    assert_eq!(stats.pages, 1, "queueing alone does not retire the page");

    let retried = runtime.handle(queued, &viewer).await;
    assert!(retried.is_ok(), "{retried:?}");
}

#[tokio::test]
async fn connect_and_upload_checks_refuse_forged_credentials_first_and_bound_the_page_lock_wait() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        command_timeout: Duration::from_millis(50),
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/slow", || Slow {
            entered: Arc::new(Notify::new()),
            release: Arc::new(Semaphore::new(0)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/slow", None, viewer.clone()).await.unwrap();
    let cell = runtime.inner.pages.read().unwrap()[&mounted.page].clone();
    let held = cell.lock().await;
    let bounded = Duration::from_secs(1);
    let deadline = || RuntimeError::Busy {
        resource: "page command deadline",
    };

    let mut forged = message(&mounted, ClientKind::Connect, "connect");
    forged.csrf = "forged".to_string();
    let forged = tokio::time::timeout(bounded, runtime.connect(forged, &viewer))
        .await
        .expect("forged connect credentials are refused without waiting on the page lock");
    assert!(
        matches!(forged, Err(RuntimeError::Unauthorized)),
        "{forged:?}"
    );
    let connect = message(&mounted, ClientKind::Connect, "connect");
    let connect = tokio::time::timeout(bounded, runtime.connect(connect, &viewer))
        .await
        .expect("connect waits for the page lock at most command_timeout");
    assert!(
        matches!(&connect, Err(error) if *error == deadline()),
        "{connect:?}"
    );

    let credentials = super::upload::credentials(&mounted);
    let mut forged = credentials.clone();
    forged.connection = "forged".to_string();
    let forged = tokio::time::timeout(bounded, runtime.upload_authorize(&forged, &viewer, 3))
        .await
        .expect("forged upload credentials are refused without waiting on the page lock");
    assert_eq!(forged, Err(RuntimeError::Unauthorized));
    let ticket = tokio::time::timeout(bounded, runtime.upload_authorize(&credentials, &viewer, 3))
        .await
        .expect("an upload ticket waits for the page lock at most command_timeout");
    assert_eq!(ticket, Err(deadline()));
    let uploaded =
        tokio::time::timeout(bounded, runtime.upload(credentials, vec![1, 2, 3], &viewer))
            .await
            .expect("a local upload waits for the page lock at most command_timeout");
    assert_eq!(uploaded.map(|file| file.token), Err(deadline()));

    let stats = runtime.metrics_snapshot();
    assert_eq!(
        (
            stats.command_lock_timeout_total,
            stats.command_busy_reject_total,
        ),
        (3, 0),
        "lock waits are bounded without taking per-page command queue slots"
    );
    assert_eq!(stats.pages, 1);
    drop(held);
}
