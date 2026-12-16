use super::with_state;
use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};
use crate::sdui::{Repeater, Schema, Select, SelectOption};
use serde_json::json;

fn games() -> Repeater {
    Repeater::make("games").schema(
        Schema::new().component(
            Select::make("game")
                .options([
                    SelectOption::new("a", "Alpha"),
                    SelectOption::new("b", "Beta"),
                    SelectOption::new("c", "Gamma"),
                ])
                .unique_across_items(),
        ),
    )
}

/// 条目 0 选了 a、条目 1 选了 b：各自面板里只有对方的值置灰，自己的值保持可选。
#[test]
fn unique_select_disables_values_chosen_in_other_items() {
    let html = with_state(
        json!({"games": [{"id": "1", "game": "a"}, {"id": "2", "game": "b"}]}),
        |ctx: &ClosureCtx<'_>| games().render_schema_to_string(ctx),
    );
    let first = html
        .split("data-livecell-key=\"repeater:games:2\"")
        .next()
        .unwrap();
    let option = |part: &str, value: &str| -> String {
        let at = part.find(&format!("data-kxed-value=\"{value}\"")).unwrap();
        let start = part[..at].rfind("<button").unwrap();
        let end = at + part[at..].find('>').unwrap();
        part[start..end].to_string()
    };
    assert!(!option(first, "a").contains("disabled"), "{first}");
    assert!(option(first, "b").contains("disabled"), "{first}");
    assert!(!option(first, "c").contains("disabled"), "{first}");
}

#[test]
fn max_items_accepts_a_closure_that_follows_state() {
    let html = |limit: usize| {
        with_state(
            json!({"games": [{"id": "1", "game": "a"}], "limit": limit}),
            |ctx: &ClosureCtx<'_>| {
                games()
                    .max_items(|ctx: &ClosureCtx<'_>| {
                        ctx.get("limit").and_then(|v| v.as_u64()).unwrap_or(0) as usize
                    })
                    .render_schema_to_string(ctx)
            },
        )
    };
    assert!(html(2).contains("data-livecell-click=\"$field.add\""));
    assert!(!html(1).contains("data-livecell-click=\"$field.add\""));
}
