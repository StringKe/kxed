use super::TagsInput;
use crate::sdui::schema::{AsField, ClosureCtx};
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn scripts_follow_split_keys_and_removable_tags() {
    for (tags, expected) in [
        (TagsInput::make("tags"), (false, true)),
        (TagsInput::make("tags").readonly(), (false, false)),
        (TagsInput::make("tags").split_keys(["Enter"]), (false, true)),
        (TagsInput::make("tags").tags(["a", "b"]), (false, true)),
        (
            TagsInput::make("tags")
                .tags(["a", "b"])
                .split_keys(["Enter"]),
            (false, true),
        ),
    ] {
        let (_, assets) = tags.render_schema_with_assets(&ClosureCtx::empty());
        let has = |suffix: &str| {
            assets.iter().any(
                |item| matches!(item, crate::ViewAsset::Script {src, ..} if src.ends_with(suffix)),
            )
        };
        assert_eq!(
            (has("kxed-sdui-components.js"), has("kxed-form-widgets.js")),
            expected
        );
    }
}

#[test]
fn suggestions_reach_the_browser_as_a_native_datalist() {
    let html = TagsInput::make("tags")
        .suggestions(["rust", "alpine"])
        .render_to_string();
    assert!(html.contains("list=\"tags-suggestions\""), "{html}");
    assert!(html.contains("id=\"tags-suggestions\""), "{html}");
    assert!(html.contains("value=\"alpine\""), "{html}");

    let plain = TagsInput::make("tags").render_to_string();
    assert!(!plain.contains("<datalist"), "{plain}");
    assert!(!plain.contains("list="), "{plain}");
}

#[test]
fn split_keys_configure_the_runtime_tags_component() {
    let html = TagsInput::make("tags")
        .separator("|")
        .split_keys(["Enter", ","])
        .render_to_string();
    assert!(html.contains("x-data=\"kxedTagsInput({"), "{html}");
    assert!(html.contains("x-on:keydown=\"keydown($event)\""), "{html}");
    assert!(
        html.contains("&quot;keys&quot;:[&quot;Enter&quot;,&quot;,&quot;]"),
        "{html}"
    );
    assert!(
        html.contains("&quot;separator&quot;:&quot;|&quot;"),
        "{html}"
    );
    assert!(html.contains("&quot;max&quot;:null"), "{html}");

    let plain = TagsInput::make("tags").render_to_string();
    assert!(
        plain.contains("&quot;keys&quot;:[&quot;Enter&quot;]"),
        "{plain}"
    );
    let readonly = TagsInput::make("tags").readonly().render_to_string();
    assert!(!readonly.contains("kxedTagsInput"), "{readonly}");
}

#[test]
fn max_tags_guards_the_browser_and_fails_on_the_server() {
    let html = TagsInput::make("tags")
        .split_keys(["Enter"])
        .max_tags(2)
        .render_to_string();
    assert!(html.contains("&quot;max&quot;:2"), "{html}");

    let errors = BTreeMap::new();
    let state = json!({"tags": ["a", "b", "c"]});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let messages = TagsInput::make("tags")
        .max_tags(2)
        .as_field()
        .validate(&ctx);
    assert_eq!(
        messages,
        vec!["The tags field must not have more than 2 tags".to_string()]
    );
}

fn validate(input: &TagsInput, state: serde_json::Value) -> Vec<String> {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    input.as_field().validate(&ctx)
}

fn render_state(input: &TagsInput, state: serde_json::Value) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = input.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

#[test]
fn unique_tags_dedupe_in_the_browser_and_fail_on_the_server() {
    let input = TagsInput::make("tags").split_keys(["Enter"]).unique();
    let html = input.render_to_string();
    assert!(html.contains("data-livecell-unique"), "{html}");
    assert!(html.contains("&quot;unique&quot;:true"), "{html}");
    let plain = TagsInput::make("tags")
        .split_keys(["Enter"])
        .render_to_string();
    assert!(!plain.contains("data-livecell-unique"), "{plain}");
    assert!(plain.contains("&quot;unique&quot;:false"), "{plain}");

    assert!(validate(&input, json!({"tags": ["a", "b"]})).is_empty());
    assert_eq!(
        validate(&input, json!({"tags": ["a", "b", " a"]})),
        vec!["The tags field must not contain duplicate tags".to_string()]
    );
    assert!(validate(&TagsInput::make("tags"), json!({"tags": ["a", "a"]})).is_empty());
}

#[test]
fn clearable_writes_an_empty_array_only_when_there_is_something_to_clear() {
    let clear = "[&quot;tags&quot;,[]]";
    let html = render_state(
        &TagsInput::make("tags").clearable(),
        json!({"tags": ["rust"]}),
    );
    assert!(html.contains(clear), "{html}");
    assert!(html.contains("aria-label=\"Clear tags\""), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$field.select\""),
        "{html}"
    );
    let empty = render_state(&TagsInput::make("tags").clearable(), json!({"tags": []}));
    assert!(!empty.contains(clear), "{empty}");
    let disabled = render_state(
        &TagsInput::make("tags").clearable().disabled(),
        json!({"tags": ["rust"]}),
    );
    assert!(!disabled.contains(clear), "{disabled}");
    let plain = render_state(&TagsInput::make("tags"), json!({"tags": ["rust"]}));
    assert!(!plain.contains(clear), "{plain}");
}

#[test]
fn delimited_hydrates_and_dehydrates_with_trim_and_unique() {
    use crate::sdui::{Dehydrator, Schema};

    let field = TagsInput::make("domains").delimited(",").unique();
    let html = render_state(&field, json!({"domains": " a.com , b.com ,  , c.com "}));
    assert!(html.contains("a.com"), "{html}");
    assert!(html.contains("b.com"), "{html}");
    assert!(html.contains("c.com"), "{html}");
    assert!(html.contains("value=\"a.com,b.com,c.com\""), "{html}");

    let dehydrator = Dehydrator::from_schema(Schema::new().component(field));
    assert_eq!(
        dehydrator.apply(&json!({"domains": [" a.com ", "b.com", "a.com", "   "]})),
        json!({"domains": "a.com,b.com"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"domains": " x.com , y.com , x.com "})),
        json!({"domains": "x.com,y.com"})
    );
    assert_eq!(dehydrator.apply(&json!({})), json!({"domains": ""}));

    let reversed = Dehydrator::from_schema(
        Schema::new().component(TagsInput::make("codes").unique().delimited(";")),
    );
    assert_eq!(
        reversed.apply(&json!({"codes": [" CN ", "US", "CN"]})),
        json!({"codes": "CN;US"})
    );
}

#[test]
fn lines_hydrates_multiline_strings_and_dehydrates_with_newlines() {
    use crate::sdui::{Dehydrator, Schema};

    let field = TagsInput::make("allowlist").lines().unique();
    let html = render_state(
        &field,
        json!({"allowlist": "10.0.0.1\r\n  10.0.0.2  \n\n10.0.0.3"}),
    );
    assert!(html.contains("10.0.0.1"), "{html}");
    assert!(html.contains("10.0.0.2"), "{html}");
    assert!(html.contains("10.0.0.3"), "{html}");

    let dehydrator = Dehydrator::from_schema(Schema::new().component(field));
    assert_eq!(
        dehydrator.apply(&json!({"allowlist": [" 10.0.0.1 ", "", "10.0.0.2", "10.0.0.1"]})),
        json!({"allowlist": "10.0.0.1\n10.0.0.2"})
    );
    assert_eq!(
        dehydrator.apply(&json!({"allowlist": []})),
        json!({"allowlist": ""})
    );
}
