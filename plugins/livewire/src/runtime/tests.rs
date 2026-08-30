use super::*;
use crate::{
    escape_text, ComponentCall, ComponentFuture, ComponentUpdate, Html, Schema, TextInput,
};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Counter {
    pub(super) value: u64,
    pub(super) dropped: Arc<AtomicBool>,
}

struct AssetPage;

impl LiveComponent for AssetPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("asset page")
    }

    fn styles(&self) -> Vec<crate::Style> {
        vec![crate::style!(file: "tests/fixtures/plugin.css")]
    }
}

impl LiveComponent for Counter {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:counters");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "increment" => {
                    self.value += 1;
                    context.notify("success", "incremented");
                    context.return_value(self.value);
                    context.dispatch_self("counter:incremented", [json!(self.value)]);
                    Ok(())
                }
                "validate" => {
                    context.invalidate("name", "Name is required");
                    Ok(())
                }
                "set" => {
                    self.value = event.payload["value"].as_u64().unwrap_or_default();
                    Ok(())
                }
                _ => Err("unknown event".to_string()),
            }
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let counter = Html::trusted(format!(
            "<div data-livewire-id=\"{}\">{}</div>",
            escape_text(context.component_id()),
            self.value
        ));
        Html::fragment([
            counter,
            context.render(Schema::new().component(TextInput::make("name").label("Name"))),
        ])
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut crate::QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "value" {
                return Err("unknown query".to_string());
            }
            context.return_value(self.value);
            Ok(())
        })
    }

    fn drop_component<'a>(&'a mut self) -> ComponentFuture<'a> {
        self.dropped.store(true, Ordering::Release);
        Box::pin(async { Ok(()) })
    }
}

pub(super) fn message(mounted: &MountedPage) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "event-1".to_string(),
        kind: ClientKind::Event,
        target: "increment".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "increment".to_string(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    }
}

#[tokio::test]
async fn mount_event_render_and_drop_share_one_component() {
    let runtime = LivewireRuntime::default();
    let dropped = Arc::new(AtomicBool::new(false));
    let component_dropped = dropped.clone();
    runtime
        .page("/counter", move || Counter {
            value: 0,
            dropped: component_dropped.clone(),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();

    assert_eq!(mounted.topics, ["public:counters"]);
    assert!(mounted.html.as_str().contains(">0</div>"));
    let response = runtime.handle(message(&mounted), &viewer).await.unwrap();
    assert_eq!(response.revision, 1);
    assert!(
        matches!(&response.effects[0], Effect::Morph { html, .. } if html.contains(">1</div>"))
    );
    assert!(
        matches!(&response.effects[1], Effect::Morph { target, html } if target == "livewire-notifications" && html.contains("incremented"))
    );

    assert_eq!(
        runtime.drop_page(&mounted.page).await.unwrap(),
        ["public:counters"]
    );
    assert!(dropped.load(Ordering::Acquire));
    let mut after_drop = message(&mounted);
    after_drop.event_id = "after-drop".to_string();
    assert_eq!(
        runtime.handle(after_drop, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
}

#[tokio::test]
async fn structured_updates_and_calls_share_one_revision_and_render() {
    let runtime = LivewireRuntime::default();
    runtime
        .page("/structured", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/structured", None, viewer.clone())
        .await
        .unwrap();
    let mut request = message(&mounted);
    request.target = "batch".to_string();
    request.updates = vec![ComponentUpdate {
        path: "set".to_string(),
        value: json!(4),
    }];
    request.calls = vec![ComponentCall {
        method: "increment".to_string(),
        params: Vec::new(),
        metadata: json!({}),
    }];

    let response = runtime.handle(request, &viewer).await.unwrap();
    assert_eq!(response.revision, 1);
    assert_eq!(response.returns, vec![json!(5)]);
    assert_eq!(response.dispatches[0].name, "counter:incremented");
    assert!(response.dispatches[0].self_only);
    assert!(
        matches!(&response.effects[0], Effect::Morph { html, .. } if html.contains(">5</div>"))
    );
}

#[tokio::test]
async fn mounted_component_assets_are_renderable_and_served_from_memory() {
    let runtime = LivewireRuntime::default();
    runtime.page("/assets", || AssetPage).unwrap();
    let mounted = runtime
        .mount("/assets", None, Viewer::anonymous())
        .await
        .unwrap();
    let document = crate::Layout::new()
        .document("Assets", &mounted)
        .to_html()
        .unwrap();
    assert!(document.contains(&format!(
        "/_livewire/assets/{:016x}/tests/fixtures/plugin.css",
        crate::content_hash(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/plugin.css"
        )))
    )));
    assert_eq!(
        runtime.asset("tests/fixtures/plugin.css"),
        Some(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/plugin.css"
        )))
    );
}

#[tokio::test]
async fn rejects_different_viewer_and_stale_revision() {
    let runtime = LivewireRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();

    assert_eq!(
        runtime
            .handle(message(&mounted), &Viewer::authenticated("bob"))
            .await,
        Err(RuntimeError::Unauthorized)
    );
    runtime.handle(message(&mounted), &viewer).await.unwrap();
    let mut stale = message(&mounted);
    stale.event_id = "event-2".to_string();
    assert_eq!(
        runtime.handle(stale, &viewer).await,
        Err(RuntimeError::Revision {
            expected: 1,
            actual: 0
        })
    );
}

#[tokio::test]
async fn deduplicates_identical_event_and_rejects_event_id_reuse() {
    let runtime = LivewireRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let event = message(&mounted);

    let first = runtime.handle(event.clone(), &viewer).await.unwrap();
    let duplicate = runtime.handle(event.clone(), &viewer).await.unwrap();
    assert_eq!(duplicate, first);

    let mut conflicting = event;
    conflicting.target = "other".to_string();
    assert_eq!(
        runtime.handle(conflicting, &viewer).await,
        Err(RuntimeError::EventIdConflict)
    );

    let mut conflicting_kind = message(&mounted);
    conflicting_kind.kind = ClientKind::Drop;
    conflicting_kind.calls.clear();
    assert_eq!(
        runtime.handle(conflicting_kind, &viewer).await,
        Err(RuntimeError::EventIdConflict)
    );
}

#[tokio::test]
async fn rejects_invalid_csrf() {
    let runtime = LivewireRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut event = message(&mounted);
    event.csrf = "invalid".to_string();

    assert_eq!(
        runtime.handle(event, &viewer).await,
        Err(RuntimeError::Unauthorized)
    );
}

#[tokio::test]
async fn validation_errors_render_on_the_same_page() {
    let runtime = LivewireRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut validate = message(&mounted);
    validate.target = "validate".to_string();
    validate.calls[0].method = "validate".to_string();

    let response = runtime.handle(validate, &viewer).await.unwrap();
    assert_eq!(response.page, mounted.page);
    assert_eq!(response.revision, 1);
    assert!(matches!(
        &response.effects[0],
        Effect::Morph { html, .. }
            if html.contains("aria-invalid=\"true\"")
                && html.contains("aria-describedby=\"name-error\"")
                && html.contains("id=\"name-error\"")
                && html.contains("data-livewire-error=\"name\"")
                && html.contains("Name is required")
    ));
    assert!(
        matches!(&response.effects[1], Effect::Validation { errors } if errors["name"][0] == "Name is required")
    );
}
