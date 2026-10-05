use kxed_livecell_sdui::*;
use serde_json::json;

/// `schema_state()` 是 runtime 与 schema 层之间唯一的结构化状态通道：runtime 只搬运
/// `serde_json::Value`，跨字段可见性、身份与本次 render 阶段全部在 schema 层闭包里求值。
struct SchemaStatePage;

impl LiveComponent for SchemaStatePage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn schema_state(&self) -> serde_json::Value {
        json!({"status": "active"})
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(
            TextInput::make("company")
                .visible(|ctx: &ClosureCtx| {
                    ctx.get("status").and_then(serde_json::Value::as_str) == Some("active")
                })
                .label(|ctx: &ClosureCtx| {
                    let operation = match ctx.operation() {
                        RenderOperation::Direct => "direct",
                        RenderOperation::Mount => "mount",
                        RenderOperation::Event => "event",
                    };
                    format!(
                        "{}:{}",
                        ctx.viewer().and_then(Viewer::subject).unwrap_or_default(),
                        operation
                    )
                }),
        )
    }
}

#[tokio::test]
async fn component_schema_state_identity_and_operation_reach_product_closures() {
    let runtime = LivecellRuntime::default();
    runtime.page("/schema", || SchemaStatePage).unwrap();
    let mounted = runtime
        .mount("/schema", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    assert!(mounted.html.__rendered().contains("alice:mount"));
    assert!(mounted.html.__rendered().contains("name=\"company\""));
}
