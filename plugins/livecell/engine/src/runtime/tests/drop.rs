use super::*;
use crate::{ComponentFuture, Html};

struct FailingDrop;

impl LiveComponent for FailingDrop {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:drop");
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
        Box::pin(async { Err(crate::LiveError::internal("drop failed")) })
    }
}

/// pagehide beacon 带的是在途命令推进前的 revision：凭据正确就必须摘除 page，
/// 否则 page 与 topic 订阅要滞留到 resume_ttl；凭据不对仍然拒绝。
#[tokio::test]
async fn a_drop_with_a_stale_revision_still_retires_the_page() {
    use super::session::{message, Subscribed};
    let runtime = LivecellRuntime::default();
    runtime.page("/counter", || Subscribed).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let advanced = runtime
        .handle(message(&mounted, ClientKind::Event, "bump"), &viewer)
        .await
        .unwrap();
    assert!(advanced.revision > mounted.revision);

    let mut forged = message(&mounted, ClientKind::Drop, "forged");
    forged.csrf = "wrong".to_string();
    assert_eq!(
        runtime.handle(forged, &viewer).await,
        Err(RuntimeError::Unauthorized)
    );
    runtime
        .handle(message(&mounted, ClientKind::Drop, "drop"), &viewer)
        .await
        .expect("a drop carrying the pre-command revision retires the page");
    let effect = Effect::Event {
        name: "counter:pushed".to_string(),
        payload: serde_json::json!({}),
    };
    assert_eq!(runtime.push("public:counters", effect).await.unwrap(), 0);
}

#[tokio::test]
async fn failed_drop_hook_still_removes_page_membership() {
    let runtime = LivecellRuntime::default();
    runtime.page("/drop", || FailingDrop).unwrap();
    let mounted = runtime
        .mount("/drop", None, Viewer::anonymous())
        .await
        .unwrap();

    assert_eq!(
        runtime.drop_page(&mounted.page).await,
        Err(RuntimeError::Component(crate::LiveError::internal(
            "drop failed"
        )))
    );
    assert!(!runtime
        .inner
        .pages
        .lock()
        .unwrap()
        .contains_key(&mounted.page));
    assert!(runtime
        .inner
        .sessions
        .lock()
        .unwrap()
        .get(&mounted.session)
        .is_none_or(|session| !session.pages.contains_key(&mounted.page)));
    assert_eq!(
        runtime
            .push(
                "public:drop",
                Effect::Event {
                    name: "late".to_string(),
                    payload: serde_json::json!({}),
                },
            )
            .await
            .unwrap(),
        0
    );
}
