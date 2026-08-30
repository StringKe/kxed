use super::*;
use crate::{ComponentFuture, Html};
use std::sync::atomic::{AtomicBool, Ordering};

struct PrivatePage {
    dropped: Arc<AtomicBool>,
}

impl LiveComponent for PrivatePage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("private:account");
        Box::pin(async { Ok(()) })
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

#[tokio::test]
async fn rejected_private_mount_drops_the_component() {
    let runtime = LivewireRuntime::default();
    let dropped = Arc::new(AtomicBool::new(false));
    runtime
        .page("/private", {
            let dropped = dropped.clone();
            move || PrivatePage {
                dropped: dropped.clone(),
            }
        })
        .unwrap();

    assert!(matches!(
        runtime.mount("/private", None, Viewer::anonymous()).await,
        Err(MountError::PrivateTopicUnauthorized)
    ));
    assert!(dropped.load(Ordering::Acquire));
    assert!(runtime.inner.pages.lock().unwrap().is_empty());
    assert!(runtime.inner.sessions.lock().unwrap().is_empty());
}
