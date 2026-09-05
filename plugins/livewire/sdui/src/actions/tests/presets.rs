use crate::actions::{CreateAction, DeleteAction, EditAction, ReplicateAction, ViewAction};

#[test]
fn destructive_presets_ship_with_a_confirmation_step() {
    let delete = DeleteAction::make().render().into_string();
    assert!(delete.contains("data-livewire-key=\"action:delete\""));
    assert!(delete.contains("role=\"dialog\""));
    assert!(delete.contains("Delete record"));
    assert!(delete.contains("This cannot be undone."));
    assert!(delete.contains("kxed-color-danger"));
    assert!(delete.contains("data-livewire-click=\"delete\""));

    let replicate = ReplicateAction::named("copy-row").render().into_string();
    assert!(replicate.contains("role=\"dialog\""));
    assert!(replicate.contains("Replicate record"));
    assert!(replicate.contains("data-livewire-click=\"copy-row\""));
}

#[test]
fn navigational_presets_dispatch_directly_without_a_modal() {
    let edit = EditAction::make().render().into_string();
    assert!(edit.contains("data-livewire-click=\"edit\""));
    assert!(edit.contains(">Edit<"));
    assert!(edit.contains("kxed-button-outlined"));
    assert!(!edit.contains("role=\"dialog\""));

    let view = ViewAction::named("inspect").render().into_string();
    assert!(view.contains("data-livewire-click=\"inspect\""));
    assert!(view.contains(">View<"));

    let create = CreateAction::make().render().into_string();
    assert!(create.contains("data-livewire-click=\"create\""));
    assert!(create.contains(">Create<"));
    assert!(!create.contains("kxed-button-outlined"));
}
