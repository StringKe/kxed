use super::*;
use crate::Html;
use std::sync::atomic::{AtomicBool, Ordering};

struct PrivatePage {
    dropped: Arc<AtomicBool>,
    fails: bool,
}

impl LiveComponent for PrivatePage {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> crate::LiveResult {
        context.subscribe("private:account");
        if self.fails {
            return Err(crate::LiveError::internal(
                "mount failed after acquiring resources",
            ));
        }
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _context: &mut EventContext<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::default()
    }

    async fn drop_component(&mut self) -> crate::LiveResult {
        self.dropped.store(true, Ordering::Release);
        Ok(())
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
