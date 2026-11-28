use super::super::{DomEvent, EventAction, HtmlAttributes, HtmlInput, ToHtml};
use serde_json::{json, Map};
use std::time::Duration;

#[test]
fn typed_actions_render_distinct_native_event_attributes() {
    let events = [
        DomEvent::Click,
        DomEvent::DoubleClick,
        DomEvent::Submit,
        DomEvent::Input,
        DomEvent::Change,
        DomEvent::Focus,
        DomEvent::Blur,
        DomEvent::KeyDown,
        DomEvent::KeyUp,
    ];
    let mut input = HtmlInput::new();
    for event in events {
        input = input.on(event, EventAction::new(event.as_str()));
    }
    let html = input.to_html();
    for event in events {
        assert!(html
            .rendered()
            .contains(&format!("data-livecell-on-{}=", event.as_str())));
    }
}

#[test]
fn action_arguments_and_modifiers_are_structured_and_the_last_binding_wins() {
    let action = EventAction::new("search")
        .arguments([json!(42), json!({"filter":"<script>"})])
        .metadata(Map::from_iter([("source".into(), json!("keyboard"))]))
        .key("Enter")
        .value()
        .prevent_default()
        .self_only()
        .debounce(Duration::from_millis(150))
        .throttle(Duration::from_millis(300));
    let value = serde_json::to_value(&action).unwrap();
    assert_eq!(value["params"], json!([42, {"filter":"<script>"}]));
    assert_eq!(value["key"], "Enter");
    assert_eq!(value["value"], true);
    assert_eq!(value["self"], true);
    assert_eq!(value["prevent"], true);
    assert_eq!(value["throttle"], 300);
    assert_eq!(value["debounce"], 0);
    let html = HtmlInput::new()
        .with_attributes(
            HtmlAttributes::new()
                .on(DomEvent::Input, EventAction::new("old"))
                .on(DomEvent::Input, action.debounce(Duration::from_millis(250))),
        )
        .to_html();
    assert_eq!(
        html.rendered().matches("data-livecell-on-input=").count(),
        1
    );
    assert!(!html.rendered().contains("old"));
    assert!(!html.rendered().contains("<script>"));
    assert!(html.rendered().contains("&lt;script&gt;"));
}
