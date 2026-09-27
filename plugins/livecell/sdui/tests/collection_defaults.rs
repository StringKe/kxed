use kxed_livecell_sdui::*;
use serde_json::{json, Value};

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
    let first = mounted.html.as_str();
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
