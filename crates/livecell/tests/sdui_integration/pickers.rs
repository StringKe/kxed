use kxed_livecell::sdui::*;
use serde_json::{json, Value};

/// 懒加载的 Cascader 与 Transfer。展开 `sh` 时组件在 event 里「取回」子级，下一次 render 由 `options_with` 交回，证明展开写入会到达组件。
struct Pickers {
    loaded: Vec<String>,
}

impl LiveComponent for Pickers {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match (&event.target[..], &event.operation) {
            ("field:region:active", ComponentOperation::Update { value }) => {
                if let Some(parent) = value.get(0).and_then(Value::as_str) {
                    self.loaded.push(parent.to_string());
                }
                Ok(())
            }
            _ => Err(LiveError::not_found(format!("unexpected {}", event.target))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let loaded = self.loaded.clone();
        ctx.render(
            Cascader::make("region").options_with(move |_| {
                let mut shanghai = CascaderOption::new("sh", "Shanghai").lazy();
                if loaded.iter().any(|parent| parent == "sh") {
                    shanghai = shanghai.children([CascaderOption::new("pd", "Pudong")]);
                }
                vec![shanghai]
            }),
            sink,
        );
        ctx.render(
            Transfer::make("members").items([
                TransferItem::new("1", "Alice"),
                TransferItem::new("2", "Bob"),
            ]),
            sink,
        );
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
    let mut page = runtime.test("/pickers", Viewer::anonymous()).await.unwrap();
    page.assert_see(">Shanghai<").assert_dont_see(">Pudong<");

    let expanded = page
        .set("field:region:active", ["sh"])
        .sync()
        .await
        .unwrap();
    let html = morph_html(expanded);
    assert!(html.contains(">Pudong<"), "{html}");
    assert!(
        html.contains("data-kxed-pick=\"[&quot;sh&quot;,&quot;pd&quot;]\""),
        "{html}"
    );

    let picked = page
        .call(FIELD_SELECT, [json!("region"), json!(["sh", "pd"])])
        .await
        .unwrap();
    let html = morph_html(picked);
    assert!(html.contains("Shanghai / Pudong"), "{html}");
}

#[tokio::test]
async fn transfer_moves_write_the_whole_target_list_through_field_select() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/pickers", || Pickers { loaded: Vec::new() })
        .unwrap();
    let mut page = runtime.test("/pickers", Viewer::anonymous()).await.unwrap();

    let moved = page
        .call(FIELD_SELECT, [json!("members"), json!(["2"])])
        .await
        .unwrap();
    let html = morph_html(moved);
    assert!(html.contains("transfer:members:target:2"), "{html}");
    assert!(!html.contains("transfer:members:source:2"), "{html}");
    assert!(html.contains("transfer:members:source:1"), "{html}");
    assert!(
        html.contains("data-kxed-value=\"[&quot;2&quot;]\""),
        "{html}"
    );
}
