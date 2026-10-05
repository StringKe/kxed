use kxed_livecell_sdui::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// 三种集合字段都只有声明值，field store 里还没有它们的数组。
struct DefaultsPage;

impl LiveComponent for DefaultsPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let email = || Schema::new().component(TextInput::make("email"));
        context.render(
            Schema::new()
                .component(TagsInput::make("labels").tags(["a", "b"]))
                .component(
                    KeyValue::make("headers")
                        .entries([KeyValueEntry::new("accept", "application/json")]),
                )
                .component(Repeater::make("members").items([
                    RepeaterItem::make("alice").schema(email()),
                    RepeaterItem::make("bob").schema(email()),
                ])),
        )
    }
}

fn call(page: &MountedPage, revision: u64, method: &str, params: Vec<Value>) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: format!("defaults-{revision}"),
        kind: ClientKind::Event,
        target: "batch".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: method.to_string(),
            params,
            metadata: json!({}),
        }],
    }
}

fn morph_html(message: &ServerMessage) -> String {
    assert_eq!(message.error, None);
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.clone()),
            _ => None,
        })
        .expect("morph effect")
}

#[tokio::test]
async fn field_calls_act_on_the_declared_items_the_page_showed() {
    let runtime = LivecellRuntime::default();
    runtime.page("/defaults", || DefaultsPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/defaults", None, viewer.clone())
        .await
        .unwrap();
    let first = mounted.html.__rendered();
    assert_eq!(
        first.matches("data-livecell-key=\"tag:labels:").count(),
        2,
        "{first}"
    );

    let removed = runtime
        .handle(
            call(
                &mounted,
                mounted.revision,
                FIELD_REMOVE,
                vec![json!("labels"), json!(0)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&removed);
    assert_eq!(
        html.matches("data-livecell-key=\"tag:labels:").count(),
        1,
        "{html}"
    );
    assert!(html.contains("value=\"b\""), "{html}");

    let added = runtime
        .handle(
            call(
                &mounted,
                removed.revision,
                FIELD_ADD,
                vec![json!("headers")],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&added);
    assert_eq!(
        html.matches("data-livecell-key=\"key-value:headers:")
            .count(),
        2,
        "{html}"
    );
    assert!(html.contains("value=\"application/json\""), "{html}");

    let dropped = runtime
        .handle(
            call(
                &mounted,
                added.revision,
                FIELD_REMOVE,
                vec![json!("members"), json!(0)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&dropped);
    assert!(!html.contains("repeater:members:alice"), "{html}");
    assert!(
        html.contains("data-livecell-key=\"repeater:members:bob\""),
        "{html}"
    );
    assert!(html.contains("name=\"members.0.email\""), "{html}");
}

/// 只有声明值的 KeyValue 表单：保存时记下 `FormState` 的提交面。
struct HeadersForm {
    form: FormState,
    saved: Arc<Mutex<Option<Value>>>,
}

impl LiveComponent for HeadersForm {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if !self.form.apply(&event) && event.target == "save" {
                *self.saved.lock().unwrap() = Some(self.form.current(context.fields()));
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(Schema::new().component(KeyValue::make("headers").entries([
            KeyValueEntry::new("accept", "application/json"),
            KeyValueEntry::new("x-trace", "on"),
        ])))
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

async fn headers_page() -> (
    LivecellRuntime,
    Viewer,
    MountedPage,
    Arc<Mutex<Option<Value>>>,
) {
    let saved = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let recorder = saved.clone();
    runtime
        .page("/headers", move || HeadersForm {
            form: FormState::new(),
            saved: recorder.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/headers", None, viewer.clone())
        .await
        .unwrap();
    (runtime, viewer, mounted, saved)
}

#[tokio::test]
async fn saving_untouched_declared_entries_submits_what_the_page_shows() {
    let (runtime, viewer, mounted, saved) = headers_page().await;
    let response = runtime
        .handle(
            call(&mounted, mounted.revision, "save", Vec::new()),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(response.error, None);
    assert_eq!(
        saved.lock().unwrap().clone().expect("save ran"),
        json!({"headers": [
            {"key": "accept", "value": "application/json"},
            {"key": "x-trace", "value": "on"},
        ]})
    );
}

#[tokio::test]
async fn a_save_batched_with_an_indexed_edit_submits_every_declared_entry() {
    let (runtime, viewer, mounted, saved) = headers_page().await;
    // 浏览器在点击时把未发出的防抖输入和保存放进同一条消息，中间没有重新渲染。
    let mut message = call(&mounted, mounted.revision, "save", Vec::new());
    message.updates = vec![ComponentUpdate {
        path: "field:headers.0.value".to_string(),
        value: json!("text/html"),
    }];
    let response = runtime.handle(message, &viewer).await.unwrap();
    assert_eq!(response.error, None);
    let submitted = saved.lock().unwrap().clone().expect("save ran");
    assert_eq!(
        submitted,
        json!({"headers": [
            {"key": "accept", "value": "text/html"},
            {"key": "x-trace", "value": "on"},
        ]})
    );
}
