use crate::fly::panel::{Panel, PanelAccess};
use crate::sdui::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, RenderCtx, RenderSink,
    Viewer,
};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::Poll;

struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// 第一次 `drop_component` 永远挂起，之后的调用立即完成。
struct Stalling {
    started: Arc<AtomicUsize>,
    finished: Arc<AtomicUsize>,
}

impl LiveComponent for Stalling {
    async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("Stalling page");
    }

    async fn drop_component(&mut self) -> LiveResult {
        if self.started.fetch_add(1, Ordering::SeqCst) == 0 {
            return std::future::pending().await;
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
        Ok(())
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
