use super::support::message;
use super::*;
use crate::{ComponentCall, ComponentFuture};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct SavePage(Arc<AtomicUsize>);

impl LiveComponent for SavePage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.0.fetch_add(1, Ordering::AcqRel);
        Box::pin(async move {
            context.navigate("/done?id=1");
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("form")
    }
}

async fn drained_page() -> (LivecellRuntime, MountedPage, Arc<AtomicUsize>) {
    let runtime = LivecellRuntime::default();
    let saves = Arc::new(AtomicUsize::new(0));
    for path in ["/form", "/done"] {
        let saves = saves.clone();
        runtime.page(path, move || SavePage(saves.clone())).unwrap();
    }
    let mounted = runtime
        .mount("/form", None, Viewer::anonymous())
        .await
        .unwrap();
    runtime.begin_drain();
    (runtime, mounted, saves)
}

#[tokio::test]
async fn a_committed_event_navigates_by_full_page_load_while_draining() {
    let (runtime, mounted, saves) = drained_page().await;
    let mut save = message(&mounted);
    save.event_id = "save-1".to_string();
    save.calls = vec![ComponentCall {
        method: "save".to_string(),
        params: Vec::new(),
        metadata: json!({}),
    }];

    let response = runtime
        .handle(save.clone(), &Viewer::anonymous())
        .await
        .unwrap();

    assert_eq!(response.error, None);
    assert_eq!(response.page, mounted.page);
    assert_eq!(response.revision, mounted.revision + 1);
    assert!(response
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Redirect { url } if url == "/done?id=1")));
    let replay = runtime.handle(save, &Viewer::anonymous()).await.unwrap();
    assert_eq!(replay, response);
    assert_eq!(saves.load(Ordering::Acquire), 1);
}

#[tokio::test]
async fn a_navigate_command_reloads_the_target_while_draining() {
    let (runtime, mounted, _) = drained_page().await;
    let mut navigate = message(&mounted);
    navigate.kind = ClientKind::Navigate;
    navigate.event_id = "nav-1".to_string();
    navigate.target = "/done?id=1".to_string();
    navigate.calls.clear();

    let response = runtime
        .handle(navigate, &Viewer::anonymous())
        .await
        .unwrap();

    assert_eq!(
        response.effects,
        vec![Effect::Redirect {
            url: "/done?id=1".to_string()
        }]
    );
    assert_eq!(response.page, mounted.page);
    assert_eq!(runtime.stats().pages, 1);
}
