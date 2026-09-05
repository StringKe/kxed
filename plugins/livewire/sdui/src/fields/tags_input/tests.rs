use super::TagsInput;
use crate::schema::{AsField, ClosureCtx};
use crate::{RenderOperation, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn suggestions_reach_the_browser_as_a_native_datalist() {
    let html = TagsInput::make("tags")
        .suggestions(["rust", "alpine"])
        .render()
        .into_string();
    assert!(html.contains("list=\"tags-suggestions\""), "{html}");
    assert!(html.contains("id=\"tags-suggestions\""), "{html}");
    assert!(html.contains("value=\"alpine\""), "{html}");

    let plain = TagsInput::make("tags").render().into_string();
    assert!(!plain.contains("<datalist"), "{plain}");
    assert!(!plain.contains("list="), "{plain}");
}

#[test]
fn split_keys_dispatch_an_input_event_the_runtime_already_listens_for() {
    let html = TagsInput::make("tags")
        .separator("|")
        .split_keys(["Enter", ","])
        .render()
        .into_string();
    assert!(html.contains("x-on:keydown="), "{html}");
    assert!(html.contains("$event.preventDefault()"), "{html}");
    assert!(html.contains("new Event(&#39;input&#39;"), "{html}");
    assert!(html.contains("&quot;Enter&quot;"), "{html}");
    assert!(html.contains("&quot;|&quot;"), "{html}");

    let plain = TagsInput::make("tags").render().into_string();
    assert!(!plain.contains("x-on:keydown"), "{plain}");
}

#[test]
fn max_tags_guards_the_browser_and_fails_on_the_server() {
    let html = TagsInput::make("tags")
        .split_keys(["Enter"])
        .max_tags(2)
        .render()
        .into_string();
    assert!(html.contains(".filter(Boolean).length &lt; 2"), "{html}");

    let errors = BTreeMap::new();
    let state = json!({"tags": ["a", "b", "c"]});
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let messages = TagsInput::make("tags")
        .max_tags(2)
        .as_field()
        .validate(&ctx);
    assert_eq!(messages, vec!["tags 最多 2 个标签。".to_string()]);
}
