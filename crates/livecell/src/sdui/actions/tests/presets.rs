use crate::sdui::actions::modal_testing::render_open;
use crate::sdui::actions::{CreateAction, DeleteAction, EditAction, ReplicateAction, ViewAction};

#[test]
fn destructive_presets_ship_with_a_confirmation_step() {
    let delete = render_open(&DeleteAction::make(), &["delete"]);
    assert!(delete.contains("data-livecell-key=\"action:delete\""));
    assert!(delete.contains("role=\"dialog\""));
    assert!(delete.contains("Delete this record?"));
    assert!(delete.contains("This cannot be undone."));
    assert!(delete.contains("kxed-color-danger"));
    assert!(delete.contains("data-livecell-click=\"delete\""));

    let replicate = render_open(&ReplicateAction::named("copy-row"), &["copy-row"]);
    assert!(replicate.contains("role=\"dialog\""));
    assert!(replicate.contains("Replicate this record?"));
    assert!(replicate.contains("data-livecell-click=\"copy-row\""));
}

#[test]
fn navigational_presets_dispatch_directly_without_a_modal() {
    let edit = EditAction::make().render_to_string();
    assert!(edit.contains("data-livecell-click=\"edit\""));
    assert!(edit.contains(">Edit<"));
    assert!(edit.contains("kxed-button-default"));
    assert!(!edit.contains("kxed-modal"));

    let view = ViewAction::named("inspect").render_to_string();
    assert!(view.contains("data-livecell-click=\"inspect\""));
    assert!(view.contains(">View<"));
    assert!(view.contains("kxed-button-default"));

    let create = CreateAction::make().render_to_string();
    assert!(create.contains("data-livecell-click=\"create\""));
    assert!(create.contains(">Create<"));
    assert!(create.contains("kxed-color-primary kxed-button-filled"));
}
