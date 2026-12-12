use crate::sdui::{LiveBinding, TextInput};
use std::time::Duration;

#[test]
fn field_triggers_select_the_expected_timing() {
    for (binding, event, delay) in [
        (LiveBinding::input(), "input", 150),
        (LiveBinding::new().on_blur(), "blur", 0),
        (LiveBinding::new().on_focus(), "focus", 0),
        (LiveBinding::new().on_change(), "change", 0),
        (LiveBinding::new().on_enter(), "enter", 0),
        (
            LiveBinding::new()
                .on_blur()
                .debounce(Duration::from_millis(250)),
            "blur",
            250,
        ),
    ] {
        let html = TextInput::make("name")
            .live_with(binding)
            .render_to_string();
        assert!(html.contains(&format!("data-livecell-events=\"{event}\"")));
        assert!(html.contains(&format!("data-livecell-debounce=\"{delay}\"")));
        assert!(!html.contains("data-livecell-throttle"));
    }
    let throttled = LiveBinding::input().throttle(Duration::from_millis(500));
    let html = TextInput::make("query")
        .live_with(throttled.clone())
        .render_to_string();
    assert!(html.contains("data-livecell-throttle=\"500\""));
    assert!(!html.contains("data-livecell-debounce"));
    let html = TextInput::make("query")
        .live_with(throttled)
        .debounce(Duration::from_millis(200))
        .render_to_string();
    assert!(html.contains("data-livecell-debounce=\"200\""));
    assert!(!html.contains("data-livecell-throttle"));
}
