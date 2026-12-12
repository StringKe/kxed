use super::support::*;
use kxed_livecell::sdui::*;
use kxed_livecell::sdui::{FIELD_ADD, FIELD_REMOVE, FIELD_REORDER};
use serde_json::json;

struct NestedFields;

impl LiveComponent for NestedFields {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Err(LiveError::not_found(format!("unexpected {}", event.target)))
    }

    fn render(&self, ctx: kxed_livecell::sdui::RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(
            Repeater::make("members").schema(
                Schema::new()
                    .component(TagsInput::make("tags").live())
                    .component(
                        Repeater::make("phones")
                            .schema(Schema::new().component(TextInput::make("number").live())),
                    ),
            ),
            sink,
        );
    }
}

#[tokio::test]
async fn nested_collection_calls_edit_the_scoped_array_in_place() {
    let runtime = LivecellRuntime::default();
    runtime.page("/nested", || NestedFields).unwrap();
    let mut page = runtime.test("/nested", Viewer::anonymous()).await.unwrap();
    page.call(FIELD_ADD, [json!("members")]).await.unwrap();
    for _ in 0..2 {
        let added = page
            .call(FIELD_ADD, [json!("members.0.phones")])
            .await
            .unwrap();
        assert!(added.error.is_none());
    }
    let html = page.html();
    assert!(html.contains("data-livecell-model=\"field:members.@1.phones.@1.number\""));
    assert!(html.contains("data-livecell-model=\"field:members.@1.phones.@2.number\""));

    page.set("field:members.0.phones.1.number", "555-0102")
        .sync()
        .await
        .unwrap();
    let reordered = page
        .call(
            FIELD_REORDER,
            [json!("members.0.phones"), json!(1), json!(-1)],
        )
        .await
        .unwrap();
    assert!(reordered.error.is_none());
    let html = morph_html(reordered);
    let moved = html.find("value=\"555-0102\"").unwrap();
    assert!(moved < html.find("members.0.phones.1.").unwrap());

    let tagged = page
        .set("field:members.0.tags", ["rust", "alpine"])
        .sync()
        .await
        .unwrap();
    assert!(morph_html(tagged).contains("tag:members.0.tags:0"));
    assert!(morph_html(tagged).contains(">rust<"));
    let removed = page
        .call(FIELD_REMOVE, [json!("members.0.tags"), json!(0)])
        .await
        .unwrap();
    assert!(removed.error.is_none());
    let html = morph_html(removed);
    assert!(!html.contains(">rust<"));
    assert!(html.contains(">alpine<"));
}
