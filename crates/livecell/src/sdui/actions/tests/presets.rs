use crate::sdui::actions::{CreateAction, DeleteAction, EditAction, ReplicateAction, ViewAction};

#[test]
fn destructive_presets_ship_with_a_confirmation_step() {
    let delete = DeleteAction::make().render().into_string();
    assert!(delete.contains("data-livecell-key=\"action:delete\""));
    assert!(delete.contains("role=\"dialog\""));
    assert!(delete.contains("Delete this record?"));
    assert!(delete.contains("This cannot be undone."));
    assert!(delete.contains("kxed-color-danger"));
    assert!(delete.contains("data-livecell-click=\"delete\""));

    let replicate = ReplicateAction::named("copy-row").render().into_string();
    assert!(replicate.contains("role=\"dialog\""));
    assert!(replicate.contains("Replicate this record?"));
    assert!(replicate.contains("data-livecell-click=\"copy-row\""));
}

#[test]
fn navigational_presets_dispatch_directly_without_a_modal() {
    let edit = EditAction::make().render().into_string();
    assert!(edit.contains("data-livecell-click=\"edit\""));
    assert!(edit.contains(">Edit<"));
    assert!(edit.contains("kxed-button-outlined"));
    assert!(edit.contains("kxed-color-default"));
    assert!(!edit.contains("role=\"dialog\""));

    let view = ViewAction::named("inspect").render().into_string();
    assert!(view.contains("data-livecell-click=\"inspect\""));
    assert!(view.contains(">View<"));
    assert!(view.contains("kxed-color-default"));
    assert!(!view.contains("kxed-color-gray"));

    let create = CreateAction::make().render().into_string();
    assert!(create.contains("data-livecell-click=\"create\""));
    assert!(create.contains(">Create<"));
    assert!(!create.contains("kxed-button-outlined"));
}
