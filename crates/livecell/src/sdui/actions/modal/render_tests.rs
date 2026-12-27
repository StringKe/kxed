use crate::hooks::{
    HookAmbient, HookPayload, OverlayHook, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::actions::Action;
use crate::sdui::{
    Placeholder, RenderCtx, RenderOperation, Schema, SchemaRender, TextInput, Textarea, Viewer,
};

#[test]
fn modal_renders_all_four_overlay_hooks_in_exact_positions() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalBodyBefore,
        |ctx| {
            let (id, kind) = match ctx.payload() {
                HookPayload::Overlay { id, kind } => (id.unwrap_or("none"), *kind),
                _ => ("wrong", "wrong"),
            };
            format!("[modal-body-before:{id}:{kind}]")
        },
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalBodyAfter,
        |_| "[modal-body-after]",
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalFooterBefore,
        |_| "[modal-footer-before]",
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalFooterAfter,
        |_| "[modal-footer-after]",
    ));

    let action = Action::make("deleteOrder")
        .label("Delete")
        .modal_heading("Confirm delete")
        .modal_schema(Schema::new().component(TextInput::make("reason")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("orders", 1).with_hook_runtime(runtime);
    let state = super::testing::open_state(&["deleteOrder"]);
    let viewer = Viewer::anonymous();
    let html = ctx
        .with_schema(&state, &viewer, RenderOperation::Direct)
        .render_to_string(action);

    let body_open = html.find("class=\"kxed-modal-body\"").expect("modal body");
    let body_before = html
        .find("[modal-body-before:deleteOrder:modal]")
        .expect("ModalBodyBefore");
    let input_at = html.find("reason").expect("modal input");
    let body_after = html.find("[modal-body-after]").expect("ModalBodyAfter");
    let footer_open = html.find("kxed-modal-footer").expect("modal footer");
    let footer_before = html
        .find("[modal-footer-before]")
        .expect("ModalFooterBefore");
    let submit_at = html
        .find("data-livecell-validate=\"true\"")
        .expect("submit button");
    let footer_after = html.find("[modal-footer-after]").expect("ModalFooterAfter");

    assert!(
        body_open < body_before
            && body_before < input_at
            && input_at < body_after
            && body_after < footer_open
            && footer_open < footer_before
            && footer_before < submit_at
            && submit_at < footer_after,
        "unexpected modal hook order: {html}"
    );
}

#[test]
fn modal_body_carries_the_declared_columns_and_marks_fields_that_take_the_row() {
    let state = super::testing::open_state(&["deleteOrder"]);
    let viewer = Viewer::anonymous();
    let render = |schema: Schema| {
        let action = Action::make("deleteOrder").modal_schema(schema);
        RenderCtx::new("orders", 1)
            .with_schema(&state, &viewer, RenderOperation::Direct)
            .render_to_string(action)
    };

    let plain = render(
        Schema::new()
            .component(TextInput::make("sku"))
            .component(Textarea::make("note"))
            .component(Textarea::make("short").column_span(1))
            .component(TextInput::make("title").column_span_md(2)),
    );
    assert!(!plain.contains("--kxed-form-cols"), "{plain}");
    assert_eq!(plain.matches("kxed-field-wide").count(), 2, "{plain}");

    let single = render(Schema::new().columns(0).component(TextInput::make("sku")));
    assert!(
        single.contains("class=\"kxed-modal-body\" style=\"--kxed-form-cols:1\""),
        "{single}"
    );
}

#[test]
fn a_placeholder_takes_the_form_row_only_when_asked() {
    let state = super::testing::open_state(&["deleteOrder"]);
    let viewer = Viewer::anonymous();
    let render = |placeholder: Placeholder| {
        let action = Action::make("deleteOrder").modal_schema(Schema::new().component(placeholder));
        RenderCtx::new("orders", 1)
            .with_schema(&state, &viewer, RenderOperation::Direct)
            .render_to_string(action)
    };

    let plain = render(Placeholder::make("note"));
    assert!(!plain.contains("--kxed-span-full"), "{plain}");

    let full = render(Placeholder::make("note").column_span_full());
    assert!(full.contains("--kxed-span-full:1 / -1"), "{full}");
}

#[test]
fn modal_produces_identical_dom_with_no_hooks() {
    let make_action = || {
        Action::make("deleteOrder")
            .label("Delete")
            .modal_heading("Confirm delete")
            .modal_schema(Schema::new().component(TextInput::make("reason")))
    };

    let state = super::testing::open_state(&["deleteOrder"]);
    let viewer = Viewer::anonymous();
    let plain_ctx = RenderCtx::new("orders", 1);
    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let hook_ctx = RenderCtx::new("orders", 1).with_hook_runtime(empty_rt);

    let plain = plain_ctx
        .with_schema(&state, &viewer, RenderOperation::Direct)
        .render_to_string(make_action());
    assert!(plain.contains("kxed-modal-body"), "{plain}");
    assert_eq!(
        plain,
        hook_ctx
            .with_schema(&state, &viewer, RenderOperation::Direct)
            .render_to_string(make_action())
    );
}
