use crate::hooks::{
    HookAmbient, HookPayload, OverlayHook, RenderHookRegistration, RenderHookRegistry,
    RenderHookRuntime,
};
use crate::sdui::actions::Action;
use crate::sdui::{Button, Drawer, RenderCtx, Schema, SchemaRender, TextInput};

#[test]
fn drawer_renders_body_before_and_after_hooks_in_exact_positions() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        OverlayHook::DrawerBodyBefore,
        |ctx| {
            let (id, kind) = match ctx.payload() {
                HookPayload::Overlay { id, kind } => (id.unwrap_or("none"), *kind),
                _ => ("wrong", "wrong"),
            };
            format!("[drawer-before:{id}:{kind}]")
        },
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::DrawerBodyAfter,
        |_| "[drawer-after]",
    ));

    let drawer = Drawer::make("filters")
        .heading("Filters")
        .schema(Schema::new().component(TextInput::make("query")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("orders", 1).with_hook_runtime(runtime);
    let html = ctx.render_to_string(drawer);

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
    registry.add(RenderHookRegistration::view(
        OverlayHook::DrawerBodyBefore,
        |_| "[slide-before]",
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::DrawerBodyAfter,
        |_| "[slide-after]",
    ));

    let action = Action::make("editItem")
        .label("Edit")
        .slide_over()
        .modal_schema(Schema::new().component(TextInput::make("title")));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("items", 1).with_hook_runtime(runtime);
    let html = ctx.render_to_string(action);

    let body_open = html
        .find("class=\"kxed-drawer-body\"")
        .expect("drawer body");
    let before_at = html.find("[slide-before]").expect("DrawerBodyBefore");
    let input_at = html
        .find("name=\"$modal:editItem.title\"")
        .expect("slide_over input");
    let after_at = html.find("[slide-after]").expect("DrawerBodyAfter");

    assert!(
        !html.contains("class=\"kxed-modal-body\""),
        "slide_over must not nest kxed-modal-body inside kxed-drawer-body: {html}"
    );
    assert!(
        body_open < before_at && before_at < input_at && input_at < after_at,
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
        plain_ctx.render_to_string(make_drawer()),
        hook_ctx.render_to_string(make_drawer())
    );
}

#[test]
fn drawer_body_carries_the_declared_form_columns() {
    let render = |schema: Schema| {
        let schema = schema.component(TextInput::make("query"));
        RenderCtx::new("orders", 1).render_to_string(Drawer::make("ship").schema(schema))
    };

    let plain = render(Schema::new());
    assert!(!plain.contains("--kxed-form-cols"), "{plain}");

    let single = render(Schema::new().columns(1));
    assert!(
        single.contains("class=\"kxed-drawer-body\" style=\"--kxed-form-cols:1\""),
        "{single}"
    );
}

/// 打开的抽屉整块移进 Portal，脱离页面根；`.kxed-drawer` 自带提交作用域，底部按钮的动作批次才会带上抽屉里改过的非 live 字段。
#[test]
fn the_portaled_drawer_root_carries_its_own_submit_scope() {
    let drawer = Drawer::make("ship")
        .heading("Ship")
        .schema(Schema::new().component(TextInput::make("tracking_no")))
        .footer(Schema::new().component(Button::make("Confirm").action("ship")));
    let html = RenderCtx::new("orders", 1).render_to_string(drawer);
    let root_at = html.find("class=\"kxed-drawer\"").expect("drawer root");
    let tag_start = html[..root_at].rfind('<').expect("root tag opens");
    let tag = &html[tag_start..root_at + html[root_at..].find('>').expect("root tag closes")];
    assert!(tag.contains("data-livecell-validate-scope"), "{tag}");
    let field_at = html
        .find("data-livecell-bind=\"field:tracking_no\"")
        .expect("field");
    let submit_at = html.find("data-livecell-click=\"ship\"").expect("submit");
    assert!(tag_start < field_at && tag_start < submit_at, "{html}");
}
