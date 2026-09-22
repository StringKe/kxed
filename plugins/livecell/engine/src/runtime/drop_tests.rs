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
        Box::pin(async { Err("drop failed".to_string()) })
    }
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
        Err(RuntimeError::Component("drop failed".to_string()))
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
