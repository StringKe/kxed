use super::*;
use crate::{Schema, TextInput};
use serde_json::json;

#[test]
fn action_without_modal_dispatches_structured_call() {
    let html = Action::make("archive")
        .label("Archive")
        .arguments([json!(42)])
        .metadata(json!({"source": "row"}))
        .render()
        .into_string();
    assert!(html.contains("data-livewire-click=\"archive\""));
    assert!(html.contains("data-livewire-params=\"[42]\""));
    assert!(html.contains("source"));
}

#[test]
fn modal_action_keeps_open_state_in_alpine_and_form_state_on_server() {
    let html = Action::make("deleteUser")
        .label("Delete")
        .modal(
            Modal::make("Delete user")
                .description("This cannot be undone")
                .schema(Schema::new().component(TextInput::make("reason").live())),
        )
        .render()
        .into_string();
    assert!(html.contains("x-data=\"{open:false}\""));
    assert!(html.contains("data-livewire-key=\"action:deleteUser\""));
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("data-livewire-model=\"field:reason\""));
    assert!(html.contains("data-livewire-click=\"deleteUser\""));
    assert!(html.contains("x-on:kxed:message-completed.dot.window"));
}

#[test]
fn link_only_emits_relative_and_http_hrefs() {
    for hostile in [
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "JavaScript:alert(1)",
    ] {
        let html = Link::make("go", hostile).render().into_string();
        assert!(html.contains("href=\"#\""), "{hostile} kept its href");
        assert!(html.contains("aria-disabled=\"true\""));
        assert!(!html.contains("data-livewire-navigate"));
        assert!(!html.to_ascii_lowercase().contains("script:"));
    }
    let html = Link::make("go", "/next?tab=1").render().into_string();
    assert!(html.contains("href=\"/next?tab=1\""));
    assert!(html.contains("data-livewire-navigate"));
    let html = Link::make("go", "https://example.test/x")
        .external()
        .render()
        .into_string();
    assert!(html.contains("href=\"https://example.test/x\""));
    assert!(!html.contains("data-livewire-navigate"));
}
