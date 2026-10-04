use super::*;
use crate::{ComponentFuture, Html};
use std::sync::atomic::{AtomicBool, Ordering};

struct PrivatePage {
    dropped: Arc<AtomicBool>,
    fails: bool,
}

impl LiveComponent for PrivatePage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("private:account");
        let fails = self.fails;
        Box::pin(async move {
            if fails {
                return Err(crate::LiveError::internal(
                    "mount failed after acquiring resources",
                ));
            }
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
        Html::default()
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.dropped.store(true, Ordering::Release);
        Box::pin(async { Ok(()) })
    }
}

fn private_runtime(fails: bool) -> (LivecellRuntime, Arc<AtomicBool>) {
    let runtime = LivecellRuntime::default();
    let dropped = Arc::new(AtomicBool::new(false));
    runtime
        .page("/private", {
            let dropped = dropped.clone();
            move || PrivatePage {
                dropped: dropped.clone(),
                fails,
            }
        })
        .unwrap();
    (runtime, dropped)
}

#[tokio::test]
async fn rejected_private_mount_drops_the_component() {
    let (runtime, dropped) = private_runtime(false);

    assert!(matches!(
        runtime.mount("/private", None, Viewer::anonymous()).await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
    assert!(dropped.load(Ordering::Acquire));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
    assert!(runtime.inner.sessions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failed_component_mount_drops_the_component() {
    let (runtime, dropped) = private_runtime(true);

    assert!(matches!(
        runtime.mount("/private", None, Viewer::anonymous()).await,
        Err(MountError::Component(_))
    ));
    assert!(dropped.load(Ordering::Acquire));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
}
