use crate::hooks::{
    HookAmbient, HookPayload, OverlayHook, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::actions::Action;
use crate::sdui::{Html, RenderCtx, Schema, SchemaRender, TextInput};

#[test]
fn modal_renders_all_four_overlay_hooks_in_exact_positions() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        OverlayHook::ModalBodyBefore,
        |ctx| {
            let (id, kind) = match ctx.payload() {
                HookPayload::Overlay { id, kind } => (id.unwrap_or("none"), *kind),
                _ => ("wrong", "wrong"),
            };
            Html::text(&format!("[modal-body-before:{id}:{kind}]"))
        },
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::ModalBodyAfter,
        |_| Html::text("[modal-body-after]"),
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::ModalFooterBefore,
        |_| Html::text("[modal-footer-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::ModalFooterAfter,
        |_| Html::text("[modal-footer-after]"),
    ));

    let action = Action::make("deleteOrder")
        .label("Delete")
        .modal_heading("Confirm delete")
        .modal_schema(Schema::new().component(TextInput::make("reason")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("orders", 1).with_hook_runtime(runtime);
    let html = ctx.render(action).into_string();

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
fn modal_produces_identical_dom_with_no_hooks() {
    let make_action = || {
        Action::make("deleteOrder")
            .label("Delete")
            .modal_heading("Confirm delete")
            .modal_schema(Schema::new().component(TextInput::make("reason")))
    };

    let plain_ctx = RenderCtx::new("orders", 1);
    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let hook_ctx = RenderCtx::new("orders", 1).with_hook_runtime(empty_rt);

    assert_eq!(
        plain_ctx.render(make_action()).into_string(),
        hook_ctx.render(make_action()).into_string()
    );
}
