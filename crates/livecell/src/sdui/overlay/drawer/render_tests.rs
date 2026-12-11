use crate::hooks::{
    HookAmbient, HookPayload, OverlayHook, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::actions::Action;
use crate::sdui::{Drawer, Html, RenderCtx, Schema, SchemaRender, TextInput};

#[test]
fn drawer_renders_body_before_and_after_hooks_in_exact_positions() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        OverlayHook::DrawerBodyBefore,
        |ctx| {
            let (id, kind) = match ctx.payload() {
                HookPayload::Overlay { id, kind } => (id.unwrap_or("none"), *kind),
                _ => ("wrong", "wrong"),
            };
            Html::text(&format!("[drawer-before:{id}:{kind}]"))
        },
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::DrawerBodyAfter,
        |_| Html::text("[drawer-after]"),
    ));

    let drawer = Drawer::make("filters")
        .heading("Filters")
        .schema(Schema::new().component(TextInput::make("query")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("orders", 1).with_hook_runtime(runtime);
    let html = ctx.render(drawer).into_string();

    let body_open = html
        .find("class=\"kxed-drawer-body\"")
        .expect("drawer body");
    let before_at = html
        .find("[drawer-before:filters:drawer]")
        .expect("DrawerBodyBefore");
    let input_at = html.find("query").expect("drawer input");
    let after_at = html.find("[drawer-after]").expect("DrawerBodyAfter");

    assert!(
        body_open < before_at && before_at < input_at && input_at < after_at,
        "unexpected drawer hook order: {html}"
    );
}

#[test]
fn slide_over_action_triggers_drawer_body_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        OverlayHook::DrawerBodyBefore,
        |_| Html::text("[slide-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        OverlayHook::DrawerBodyAfter,
        |_| Html::text("[slide-after]"),
    ));

    let action = Action::make("editItem")
        .label("Edit")
        .slide_over()
        .modal_schema(Schema::new().component(TextInput::make("title")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("items", 1).with_hook_runtime(runtime);
    let html = ctx.render(action).into_string();

    let body_open = html
        .find("class=\"kxed-drawer-body\"")
        .expect("drawer body");
    let before_at = html.find("[slide-before]").expect("DrawerBodyBefore");
    let modal_body = html.find("class=\"kxed-modal-body\"").expect("modal body");
    let after_at = html.find("[slide-after]").expect("DrawerBodyAfter");

    assert!(
        body_open < before_at && before_at < modal_body && modal_body < after_at,
        "unexpected slide_over hook order: {html}"
    );
}

#[test]
fn drawer_produces_identical_dom_with_no_hooks() {
    let make_drawer = || {
        Drawer::make("filters")
            .heading("Filters")
            .schema(Schema::new().component(TextInput::make("query")))
    };

    let plain_ctx = RenderCtx::new("orders", 1);
    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let hook_ctx = RenderCtx::new("orders", 1).with_hook_runtime(empty_rt);

    assert_eq!(
        plain_ctx.render(make_drawer()).into_string(),
        hook_ctx.render(make_drawer()).into_string()
    );
}
