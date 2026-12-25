use super::*;

struct FailingDrop;

impl LiveComponent for FailingDrop {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> crate::LiveResult {
        ctx.subscribe("public:drop");
        Ok(())
    }

    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {}

    async fn drop_component(&mut self) -> crate::LiveResult {
        Err(crate::LiveError::internal("drop failed"))
    }
}

/// pagehide beacon 带的是在途命令推进前的 revision：凭据正确就必须摘除 page，否则 page 与 topic 订阅要滞留到 resume_idle_timeout；凭据不对仍然拒绝。
#[tokio::test]
async fn a_drop_with_a_stale_revision_still_retires_the_page() {
    use super::session::{Subscribed, message};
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
    assert_eq!(
        runtime.broadcast("public:counters", effect).await.unwrap(),
        0
    );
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
    assert!(
        !runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&mounted.page)
    );
    assert!(
        runtime
            .inner
            .sessions
            .read()
            .unwrap()
            .get(&mounted.session)
            .is_none_or(|session| !session.pages.contains_key(&mounted.page))
    );
    assert_eq!(
        runtime
            .broadcast(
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
