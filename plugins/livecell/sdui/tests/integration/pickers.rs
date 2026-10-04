use kxed_livecell_sdui::*;
use serde_json::{json, Value};

/// 懒加载的 Cascader 与 Transfer。展开 `sh` 时组件在 event 里「取回」子级，
/// 下一次 render 由 `options_with` 交回，证明展开写入会到达组件。
struct Pickers {
    loaded: Vec<String>,
}

impl LiveComponent for Pickers {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match (&event.target[..], &event.operation) {
                ("field:region:active", ComponentOperation::Update { value }) => {
                    if let Some(parent) = value.get(0).and_then(Value::as_str) {
                        self.loaded.push(parent.to_string());
                    }
                    Ok(())
                }
                _ => Err(LiveError::not_found(format!("unexpected {}", event.target))),
            }
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let loaded = self.loaded.clone();
        Html::fragment([
            context.render(Cascader::make("region").options_with(move |_| {
                let mut shanghai = CascaderOption::new("sh", "Shanghai").lazy();
                if loaded.iter().any(|parent| parent == "sh") {
                    shanghai = shanghai.children([CascaderOption::new("pd", "Pudong")]);
                }
                vec![shanghai]
            })),
            context.render(Transfer::make("members").items([
                TransferItem::new("1", "Alice"),
                TransferItem::new("2", "Bob"),
            ])),
        ])
    }
}

fn message(
    mounted: &MountedPage,
    revision: u64,
    event_id: &str,
    updates: Vec<ComponentUpdate>,
    calls: Vec<ComponentCall>,
) -> ClientMessage {
    let target = calls
        .first()
        .map(|call| call.method.clone())
        .or_else(|| updates.first().map(|update| update.path.clone()))
        .unwrap_or_default();
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target,
        payload: json!({}),
        updates,
        calls,
    }
}

fn select(params: Vec<Value>) -> ComponentCall {
    ComponentCall {
        method: FIELD_SELECT.to_string(),
        params,
        metadata: json!({}),
    }
}

fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn cascader_expansion_reaches_the_component_and_lazy_children_render() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/pickers", || Pickers { loaded: Vec::new() })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/pickers", None, viewer.clone())
        .await
        .unwrap();
    let first = mounted.html.clone().into_string();
    assert!(first.contains(">Shanghai<"), "{first}");
    assert!(!first.contains(">Pudong<"), "{first}");

    let expand = ComponentUpdate {
        path: "field:region:active".to_string(),
        value: json!(["sh"]),
    };
    let expanded = runtime
        .handle(
            message(
                &mounted,
                mounted.revision,
                "expand",
                vec![expand],
                Vec::new(),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&expanded);
    assert!(html.contains(">Pudong<"), "{html}");
    assert!(
        html.contains("data-kxed-pick=\"[&quot;sh&quot;,&quot;pd&quot;]\""),
        "{html}"
    );

    let picked = runtime
        .handle(
            message(
                &mounted,
                expanded.revision,
                "pick",
                Vec::new(),
                vec![select(vec![json!("region"), json!(["sh", "pd"])])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&picked);
    assert!(html.contains("Shanghai / Pudong"), "{html}");
}

#[tokio::test]
async fn transfer_moves_write_the_whole_target_list_through_field_select() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/pickers", || Pickers { loaded: Vec::new() })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/pickers", None, viewer.clone())
        .await
        .unwrap();

    let moved = runtime
        .handle(
            message(
                &mounted,
                mounted.revision,
                "move",
                Vec::new(),
                vec![select(vec![json!("members"), json!(["2"])])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&moved);
    assert!(html.contains("transfer:members:target:2"), "{html}");
    assert!(!html.contains("transfer:members:source:2"), "{html}");
    assert!(html.contains("transfer:members:source:1"), "{html}");
    assert!(
        html.contains("data-kxed-value=\"[&quot;2&quot;]\""),
        "{html}"
    );
}
