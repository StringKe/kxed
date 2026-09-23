use crate::{DomEvent, EventAction, LiveBinding, TextInput};
use serde_json::json;

#[test]
fn field_triggers_select_the_expected_timing() {
    for (binding, event, delay) in [
        (LiveBinding::input(), "input", 150),
        (LiveBinding::new().on_blur(), "blur", 0),
        (LiveBinding::new().on_focus(), "focus", 0),
        (LiveBinding::new().on_change(), "change", 0),
        (LiveBinding::new().on_enter(), "enter", 0),
        (LiveBinding::new().on_blur().debounce(250), "blur", 250),
    ] {
        let html = TextInput::make("name")
            .live_with(binding)
            .render()
            .into_string();
        assert!(html.contains(&format!("data-livecell-events=\"{event}\"")));
        assert!(html.contains(&format!("data-livecell-debounce=\"{delay}\"")));
        assert!(!html.contains("data-livecell-throttle"));
    }
    let html = TextInput::make("query")
        .live_with(LiveBinding::input().throttle(500))
        .render()
        .into_string();
    assert!(html.contains("data-livecell-throttle=\"500\""));
    assert!(!html.contains("data-livecell-debounce"));
    let html = TextInput::make("query")
        .live_with(LiveBinding::input().throttle(500))
        .debounce(200_u64)
        .render()
        .into_string();
    assert!(html.contains("data-livecell-debounce=\"200\""));
    assert!(!html.contains("data-livecell-throttle"));
}

#[test]
fn fields_bind_independent_actions_on_the_control_and_escape_arguments() {
    let html = TextInput::make("query")
        .on(DomEvent::Focus, EventAction::new("open"))
        .on(DomEvent::Blur, EventAction::new("validate").value())
        .on(
            DomEvent::KeyDown,
            EventAction::new("search")
                .key("Enter")
                .prevent_default()
                .arguments([json!("<script>\"")]),
        )
        .render()
        .into_string();
    let input = html
        .split("<input")
        .nth(1)
        .unwrap()
        .split('>')
        .next()
        .unwrap();
    assert!(input.contains("data-livecell-on-focus="));
    assert!(input.contains("data-livecell-on-blur="));
    assert!(input.contains("data-livecell-on-keydown="));
    assert!(input.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("data-livecell-model"));
}
