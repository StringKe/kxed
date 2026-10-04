use super::support::*;
use kxed_livecell_sdui::*;
use kxed_livecell_sdui::{FIELD_ADD, FIELD_REMOVE, FIELD_REORDER};
use serde_json::json;

struct NestedFields;

impl LiveComponent for NestedFields {
    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move { Err(LiveError::not_found(format!("unexpected {}", event.target))) })
    }

    fn render(&self, context: kxed_livecell_sdui::RenderContext<'_>) -> Html {
        context.render(
            Repeater::make("members").schema(
                Schema::new()
                    .component(TagsInput::make("tags").live())
                    .component(
                        Repeater::make("phones")
                            .schema(Schema::new().component(TextInput::make("number").live())),
                    ),
            ),
        )
    }
}

#[tokio::test]
async fn nested_collection_calls_edit_the_scoped_array_in_place() {
    let runtime = LivecellRuntime::default();
    runtime.page("/nested", || NestedFields).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/nested", None, viewer.clone())
        .await
        .unwrap();
    let member = runtime
        .handle(
            call(&mounted, "add-member", FIELD_ADD, vec![json!("members")]),
            &viewer,
        )
        .await
        .unwrap();
    let mut previous = member;
    for event_id in ["add-phone-1", "add-phone-2"] {
        previous = runtime
            .handle(
                follow(
                    &mounted,
                    &previous,
                    event_id,
                    FIELD_ADD,
                    vec![json!("members.0.phones")],
                ),
                &viewer,
            )
            .await
            .unwrap();
        assert!(previous.error.is_none());
    }
    let html = morph_html(&previous);
    assert!(html.contains("data-livecell-model=\"field:members.@1.phones.@1.number\""));
    assert!(html.contains("data-livecell-model=\"field:members.@1.phones.@2.number\""));

    let numbered = runtime
        .handle(
            update(
                &mounted,
                &previous,
                "number-2",
                "field:members.0.phones.1.number",
                json!("555-0102"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let reordered = runtime
        .handle(
            follow(
                &mounted,
                &numbered,
                "reorder-phone",
                FIELD_REORDER,
                vec![json!("members.0.phones"), json!(1), json!(-1)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reordered.error.is_none());
    let html = morph_html(&reordered);
    let moved = html.find("value=\"555-0102\"").unwrap();
    assert!(moved < html.find("members.0.phones.1.").unwrap());

    let tagged = runtime
        .handle(
            patch(
                &mounted,
                reordered.revision,
                "tags",
                "field:members.0.tags",
                json!(["rust", "alpine"]),
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(morph_html(&tagged).contains("tag:members.0.tags:0"));
    assert!(morph_html(&tagged).contains(">rust<"));
    let removed = runtime
        .handle(
            follow(
                &mounted,
                &tagged,
                "tag-rm",
                FIELD_REMOVE,
                vec![json!("members.0.tags"), json!(0)],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(removed.error.is_none());
    let html = morph_html(&removed);
    assert!(!html.contains(">rust<"));
    assert!(html.contains(">alpine<"));
}
