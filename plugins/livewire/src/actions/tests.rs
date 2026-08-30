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
