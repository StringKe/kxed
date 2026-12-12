use super::{MentionOption, MentionQuery, Mentions};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn render_with(field: &Mentions, state: Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    field.render_schema_to_string(&ctx)
}

fn people() -> Mentions {
    Mentions::make("comment").prefixes(['@', '#']).options([
        MentionOption::new("alice").label("Alice Chen"),
        MentionOption::new("alan").label("Alan Wu"),
        MentionOption::new("bob").label("Bob Li"),
        MentionOption::new("release").prefix('#'),
    ])
}

#[test]
fn without_a_query_the_popup_is_hidden_and_the_query_channel_is_wired() {
    let html = render_with(&people(), json!({"comment": "hello"}));
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("aria-multiline=\"true\""), "{html}");
    assert!(html.contains("aria-expanded=\"false\""), "{html}");
    assert!(html.contains("aria-controls=\"comment-listbox\""), "{html}");
    assert!(html.contains("data-livecell-mentions=\"@#\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:comment:mention\""),
        "{html}"
    );
    assert!(html.contains("data-kxed-mention-query"), "{html}");
    assert!(html.contains(" hidden"), "{html}");
    assert!(html.contains(">hello</textarea>"), "{html}");
}

#[test]
fn the_stored_query_selects_candidates_by_prefix_and_text() {
    let html = render_with(
        &people(),
        json!({"comment": "hi @al", "comment:mention": "@al"}),
    );
    assert!(html.contains("aria-expanded=\"true\""), "{html}");
    assert!(html.contains(">Alice Chen<"), "{html}");
    assert!(html.contains(">Alan Wu<"), "{html}");
    assert!(!html.contains(">Bob Li<"), "{html}");
    assert!(html.contains("data-kxed-mention-value=\"alice\""), "{html}");
    assert!(html.contains("value=\"@al\""), "{html}");
    assert!(!html.contains("data-livecell-click"), "{html}");

    let topics = render_with(&people(), json!({"comment:mention": "#re"}));
    assert!(
        topics.contains("data-kxed-mention-value=\"release\""),
        "{topics}"
    );
    assert!(!topics.contains(">Alice Chen<"), "{topics}");

    let none = render_with(&people(), json!({"comment:mention": "@zz"}));
    assert!(none.contains("No matches"), "{none}");
}

#[test]
fn queries_with_an_unconfigured_prefix_keep_the_popup_closed() {
    let field = Mentions::make("comment").options([MentionOption::new("alice")]);
    let html = render_with(&field, json!({"comment:mention": "#al"}));
    assert!(html.contains("aria-expanded=\"false\""), "{html}");
    assert!(!html.contains("data-kxed-mention-value"), "{html}");
}

#[test]
fn remote_candidates_read_the_parsed_query() {
    let field = Mentions::make("comment").options_with(|ctx| {
        let query = MentionQuery::read(ctx, ctx.name()).expect("query present");
        vec![MentionOption::new(format!(
            "{}{}",
            query.text, query.prefix
        ))]
    });
    let html = render_with(&field, json!({"comment:mention": "@bo"}));
    assert!(html.contains("data-kxed-mention-value=\"bo@\""), "{html}");

    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"comment:mention": "@"});
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    assert_eq!(
        MentionQuery::read(&ctx, "comment"),
        Some(MentionQuery {
            prefix: '@',
            text: String::new()
        })
    );
    assert_eq!(MentionQuery::read(&ctx, "other"), None);
}

#[test]
fn disabled_and_readonly_drop_the_suggestion_wiring() {
    for field in [people().disabled(), people().readonly()] {
        let html = render_with(&field, json!({"comment:mention": "@al"}));
        assert!(!html.contains("role=\"combobox\""), "{html}");
        assert!(!html.contains("data-livecell-mentions"), "{html}");
        assert!(!html.contains("role=\"listbox\""), "{html}");
    }
}
