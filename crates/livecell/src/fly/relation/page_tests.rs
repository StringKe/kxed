use super::*;
use crate::fly::resource::tests::support::Notes;
use crate::sdui::{LiveErrorKind, PushTransport};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct PassthroughStub {
    info_hits: Arc<AtomicUsize>,
    stream_hits: Arc<AtomicUsize>,
    allow_query: Arc<AtomicBool>,
}

impl LiveComponent for PassthroughStub {
    fn parent_label(&self) -> Option<String> {
        Some("Parent Record".to_owned())
    }

    fn breadcrumb_label(&self) -> Option<String> {
        Some("Child Action".to_owned())
    }

    fn push_transport(&self) -> Option<PushTransport> {
        Some(PushTransport::Sse)
    }

    fn should_clear_on_forbidden_event(&self) -> bool {
        true
    }

    async fn info(&mut self, _: &TopicMessage, _: &mut EventCtx<'_>) -> LiveResult {
        self.info_hits.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn streams(&self) -> Vec<StreamSpec> {
        vec![StreamSpec::new("child.poll", futures_util::stream::empty())]
    }

    async fn on_stream(&mut self, _: StreamItem, _: &mut EventCtx<'_>) -> LiveResult {
        self.stream_hits.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn authorize_query(&mut self, _: &Viewer) -> LiveResult {
        if self.allow_query.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(LiveError::forbidden("child query denied"))
        }
    }

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        "stub"
    }
}

fn bound_stub(
    kind: PageKind,
    info_hits: Arc<AtomicUsize>,
    stream_hits: Arc<AtomicUsize>,
    allow_query: Arc<AtomicBool>,
) -> BoundPage<u64, Notes> {
    let mut page = BoundPage::new(
        ResourceRoutes::new("/notes/{note}/comments"),
        "note".to_owned(),
        Arc::new(|_: u64| Notes::seed()),
        kind,
    );
    page.inner = Some(ComponentBox::new(PassthroughStub {
        info_hits,
        stream_hits,
        allow_query,
    }));
    page
}

#[tokio::test]
async fn bound_page_forwards_all_live_component_capabilities() {
    let info_hits = Arc::new(AtomicUsize::new(0));
    let stream_hits = Arc::new(AtomicUsize::new(0));
    let allow_query = Arc::new(AtomicBool::new(true));
    let mut page = bound_stub(
        PageKind::List,
        info_hits.clone(),
        stream_hits.clone(),
        allow_query.clone(),
    );

    assert_eq!(page.parent_label().as_deref(), Some("Parent Record"));
    assert_eq!(page.breadcrumb_label().as_deref(), Some("Child Action"));
    assert_eq!(page.push_transport(), Some(PushTransport::Sse));
    assert!(page.should_clear_on_forbidden_event());
    let specs = page.streams();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].key(), "child.poll");

    let viewer = Viewer::authenticated("alice");
    page.authorize_query(&viewer).await.unwrap();
    allow_query.store(false, Ordering::SeqCst);
    let denied = page.authorize_query(&viewer).await.unwrap_err();
    assert_eq!(denied.kind(), LiveErrorKind::Forbidden);

    let mut ctx = EventCtx::new(&viewer);
    let msg = TopicMessage {
        topic: "comments".to_owned(),
        name: "changed".to_owned(),
        payload: Value::Null,
    };
    page.info(&msg, &mut ctx).await.unwrap();
    assert_eq!(info_hits.load(Ordering::SeqCst), 1);

    page.on_stream(
        StreamItem::new("child.poll".to_owned(), Value::Null),
        &mut ctx,
    )
    .await
    .unwrap();
    assert_eq!(stream_hits.load(Ordering::SeqCst), 1);

    // Edit 页的 `parent_label` 代表子记录本身，不覆盖父记录面包屑段。
    let edit_page = bound_stub(
        PageKind::Edit,
        Arc::default(),
        Arc::default(),
        Arc::new(AtomicBool::new(true)),
    );
    assert_eq!(edit_page.parent_label(), None);
}

#[tokio::test]
async fn unmounted_bound_page_returns_safe_defaults_for_forwarded_methods() {
    let mut page = BoundPage::new(
        ResourceRoutes::new("/notes/{note}/comments"),
        "note".to_owned(),
        Arc::new(|_: u64| Notes::seed()),
        PageKind::List,
    );
    assert_eq!(page.parent_label(), None);
    assert_eq!(page.breadcrumb_label(), None);
    assert_eq!(page.push_transport(), None);
    assert!(!page.should_clear_on_forbidden_event());
    assert!(page.streams().is_empty());

    let viewer = Viewer::authenticated("alice");
    let missing = page.authorize_query(&viewer).await.unwrap_err();
    assert_eq!(missing.kind(), LiveErrorKind::NotFound);

    let mut ctx = EventCtx::new(&viewer);
    let msg = TopicMessage {
        topic: "comments".to_owned(),
        name: "changed".to_owned(),
        payload: Value::Null,
    };
    page.info(&msg, &mut ctx).await.unwrap();
    page.on_stream(
        StreamItem::new("child.poll".to_owned(), Value::Null),
        &mut ctx,
    )
    .await
    .unwrap();
}
