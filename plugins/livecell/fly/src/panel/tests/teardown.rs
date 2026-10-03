use crate::panel::{Panel, PanelAccess, PanelFuture};
use kxed_livecell_sdui::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellRuntime,
    RenderContext, Viewer,
};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::Poll;

struct Open;

impl PanelAccess for Open {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}

/// 第一次 `drop_component` 永远挂起，之后的调用立即完成。
struct Stalling {
    started: Arc<AtomicUsize>,
    finished: Arc<AtomicUsize>,
}

impl LiveComponent for Stalling {
    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("Stalling page")
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        if self.started.fetch_add(1, Ordering::SeqCst) == 0 {
            return Box::pin(std::future::pending());
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn an_interrupted_page_drop_still_releases_the_inner_component_on_retry() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();
    let (page_started, page_finished) = (started.clone(), finished.clone());
    Panel::new("admin", "/admin", Arc::new(Open))
        .page("work", "Work", move || Stalling {
            started: page_started.clone(),
            finished: page_finished.clone(),
        })
        .register(&runtime)
        .unwrap();
    let mounted = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();

    let pending = {
        let mut dropping = std::pin::pin!(runtime.drop_page(&mounted.page));
        std::future::poll_fn(|cx| Poll::Ready(dropping.as_mut().poll(cx).is_pending())).await
    };
    assert!(pending);
    assert_eq!(started.load(Ordering::SeqCst), 1);

    runtime.shutdown().await.unwrap();
    assert_eq!(started.load(Ordering::SeqCst), 2);
    assert_eq!(finished.load(Ordering::SeqCst), 1);
}
