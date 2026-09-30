use super::*;
use std::sync::atomic::Ordering;

impl LivecellRuntime {
    pub fn begin_drain(&self) {
        self.inner.accepting.store(false, Ordering::Release);
    }

    pub async fn shutdown(&self) -> Result<(), RuntimeError> {
        self.begin_drain();
        let pages: Vec<_> = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .drain()
            .map(|(_, state)| state)
            .collect();
        self.inner.topics.lock().expect("Livecell topics").clear();
        self.inner
            .sessions
            .lock()
            .expect("Livecell sessions")
            .clear();
        let mut first_error = None;
        for state in pages {
            let mut state = state.lock().await;
            if state.retired {
                continue;
            }
            state.retired = true;
            if let Err(error) = unwind::drop_component(state.component.as_mut()).await {
                first_error.get_or_insert(RuntimeError::Component(error));
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext, Viewer,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct LifecycleComponent(Arc<AtomicUsize>);

    impl LiveComponent for LifecycleComponent {
        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::text("page")
        }

        fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
            self.0.fetch_add(1, Ordering::AcqRel);
            Box::pin(async { Ok(()) })
        }
    }

    #[tokio::test]
    async fn drain_rejects_mount_and_shutdown_drops_every_page() {
        let runtime = LivecellRuntime::default();
        let drops = Arc::new(AtomicUsize::new(0));
        let component_drops = drops.clone();
        runtime
            .page("/lifecycle", move || {
                LifecycleComponent(component_drops.clone())
            })
            .expect("register lifecycle page");
        runtime
            .mount("/lifecycle", None, Viewer::anonymous())
            .await
            .expect("mount first page");
        runtime
            .mount("/lifecycle", None, Viewer::anonymous())
            .await
            .expect("mount second page");

        runtime.begin_drain();
        assert!(matches!(
            runtime.mount("/lifecycle", None, Viewer::anonymous()).await,
            Err(MountError::Draining)
        ));
        runtime.shutdown().await.expect("shutdown runtime");
        assert_eq!(drops.load(Ordering::Acquire), 2);
    }
}
