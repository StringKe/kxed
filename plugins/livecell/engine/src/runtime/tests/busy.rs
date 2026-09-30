use super::session::message;
use super::*;
use crate::{ComponentFuture, Html};
use std::time::Duration;
use tokio::sync::{Notify, Semaphore};

#[derive(Clone)]
struct Slow {
    entered: Arc<Notify>,
    release: Arc<Semaphore>,
}

impl LiveComponent for Slow {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.entered.notify_one();
            self.release
                .acquire()
                .await
                .expect("release semaphore")
                .forget();
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("slow")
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
    let runtime = LivecellRuntime::try_new(LivecellLimits {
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
        Duration::from_secs(1),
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
    assert_eq!(runtime.stats().command_busy_rejected, 1);

    let mut forged = event(&mounted, "forged");
    forged.csrf = "forged".to_string();
    let forged = tokio::time::timeout(Duration::from_secs(1), runtime.handle(forged, &viewer))
        .await
        .expect("a forged command is refused without waiting on the page lock");
    assert_eq!(forged, Err(RuntimeError::Unauthorized));
    assert_eq!(runtime.stats().command_busy_rejected, 1);

    slow.release.add_permits(1);
    assert!(running.await.unwrap().is_ok());
    assert!(matches!(
        queued.await.unwrap(),
        Err(RuntimeError::Revision { .. })
    ));

    let mut next = event(&mounted, "next");
    next.revision = mounted.revision + 1;
    slow.release.add_permits(1);
    let next = tokio::time::timeout(Duration::from_secs(1), runtime.handle(next, &viewer))
        .await
        .expect("released queue slots admit the next command");
    assert!(next.is_ok(), "{next:?}");
}

#[tokio::test]
async fn a_command_that_waits_past_the_deadline_for_the_page_lock_is_counted_apart() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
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
    let cell = runtime.inner.pages.lock().unwrap()[&mounted.page].clone();
    let held = cell.lock().await;

    let answered = runtime.handle(event(&mounted, "waiting"), &viewer).await;
    assert_eq!(
        answered,
        Err(RuntimeError::Busy {
            resource: "page command deadline"
        })
    );
    let stats = runtime.stats();
    assert_eq!(
        (stats.command_lock_timeouts, stats.command_timeouts),
        (1, 0)
    );
    assert_eq!(
        stats.pages, 1,
        "waiting for the lock does not retire the page"
    );
    drop(held);
}
