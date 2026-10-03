use super::*;
use futures_util::future::{select, BoxFuture, Either, FutureExt};
use futures_util::stream::{FuturesUnordered, StreamExt};
use std::future::Future;
use std::sync::atomic::Ordering;

impl LivecellRuntime {
    pub fn begin_drain(&self) {
        self.inner.accepting.store(false, Ordering::Release);
    }

    pub async fn shutdown(&self) -> Result<(), RuntimeError> {
        self.shutdown_until(std::future::pending()).await
    }

    /// 各 page 并发 drop：一个卡住的 page 不拖住其余 page 的 `drop_component`。
    /// `window` 结束时仍未完成的 page 计数告警后放弃，单个 page 的 drop 失败同样只告警，与 sweep 一致。
    pub async fn shutdown_until(
        &self,
        window: impl Future<Output = ()>,
    ) -> Result<(), RuntimeError> {
        self.begin_drain();
        let pages: Vec<_> = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .drain()
            .collect();
        self.inner.topics.lock().expect("Livecell topics").clear();
        self.inner
            .sessions
            .lock()
            .expect("Livecell sessions")
            .clear();
        let mut dropping: FuturesUnordered<BoxFuture<'static, (String, Result<(), String>)>> =
            pages
                .into_iter()
                .map(|(page, state)| retire(self.inner.clone(), page, state).boxed())
                .collect();
        for job in self.inner.take_retiring() {
            dropping.push(retiring::retire_component(self.inner.clone(), job).boxed());
        }
        let deferred = self.inner.clone();
        dropping.push(
            async move {
                deferred.deferred_retirements.closed().await;
                ("deferred retirements".to_string(), Ok(()))
            }
            .boxed(),
        );
        let mut window = std::pin::pin!(window);
        loop {
            let step = match select(dropping.next(), window.as_mut()).await {
                Either::Left((next, _)) => Some(next),
                Either::Right(_) => None,
            };
            let Some(next) = step else {
                tracing::warn!(skipped = dropping.len(), "Livecell shutdown window ended before every page finished drop_component; the remaining pages are skipped");
                break;
            };
            let Some((page, result)) = next else {
                break;
            };
            if let Err(error) = result {
                tracing::warn!(page = %page, error = %error, "Livecell component drop failed during shutdown");
            }
        }
        Ok(())
    }
}

async fn retire(
    inner: Arc<RuntimeInner>,
    page: String,
    state: Arc<PageCell>,
) -> (String, Result<(), String>) {
    let mut state = state.lock().await;
    if state.retired {
        return (page, Ok(()));
    }
    state.retired = true;
    let result = inner.release(state.component.as_mut()).await;
    (page, result)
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

    struct StuckComponent;

    impl LiveComponent for StuckComponent {
        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::text("stuck")
        }

        fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
            Box::pin(std::future::pending())
        }
    }

    #[tokio::test]
    async fn a_stuck_page_does_not_keep_the_other_pages_from_dropping() {
        let runtime = LivecellRuntime::default();
        let drops = Arc::new(AtomicUsize::new(0));
        let component_drops = drops.clone();
        runtime
            .page("/lifecycle", move || {
                LifecycleComponent(component_drops.clone())
            })
            .expect("register lifecycle page");
        runtime
            .page("/stuck", || StuckComponent)
            .expect("register stuck page");
        runtime
            .mount("/stuck", None, Viewer::anonymous())
            .await
            .expect("mount stuck page");
        for _ in 0..2 {
            runtime
                .mount("/lifecycle", None, Viewer::anonymous())
                .await
                .expect("mount healthy page");
        }

        let observed = drops.clone();
        let window = async move {
            while observed.load(Ordering::Acquire) < 2 {
                tokio::task::yield_now().await;
            }
        };
        runtime
            .shutdown_until(window)
            .await
            .expect("a page skipped at the window end is not a drop failure");
        assert_eq!(drops.load(Ordering::Acquire), 2);
        assert_eq!(runtime.stats().pages, 0);
    }

    struct FailingDropComponent;

    impl LiveComponent for FailingDropComponent {
        fn event<'a>(
            &'a mut self,
            _event: ComponentEvent,
            _context: &'a mut EventContext<'_>,
        ) -> ComponentFuture<'a> {
            Box::pin(async { Ok(()) })
        }

        fn render(&self, _context: RenderContext<'_>) -> Html {
            Html::text("failing")
        }

        fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
            Box::pin(async { Err("drop failed".to_string()) })
        }
    }

    #[tokio::test]
    async fn a_failed_drop_is_a_warning_like_a_skipped_page() {
        let runtime = LivecellRuntime::default();
        runtime
            .page("/failing", || FailingDropComponent)
            .expect("register failing page");
        runtime
            .mount("/failing", None, Viewer::anonymous())
            .await
            .expect("mount failing page");

        runtime
            .shutdown()
            .await
            .expect("a failed drop does not fail shutdown");
        assert_eq!(runtime.stats().pages, 0);
    }
}
