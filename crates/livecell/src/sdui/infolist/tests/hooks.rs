use super::{Infolist, Render, TextEntry};
use crate::hooks::{
    FormHook, HookAmbient, HookPayload, HookResourcePageKind, HookScope, RenderHookRegistration,
    RenderHookRegistry, RenderHookRuntime,
};
use crate::sdui::actions::{Button, Link};
use crate::sdui::fields::TextInput;
use crate::sdui::render_form;
use crate::sdui::{Html, RenderCtx, Schema, SchemaComponent};
use serde_json::json;

fn marker(tag: &'static str) -> Html {
    Html::dangerously_from_raw(format!("<span data-hook=\"{tag}\"></span>"))
}

#[test]
fn infolist_hooks_render_before_and_after_dl_with_record_payload() {
    let mut registry = RenderHookRegistry::new();
    registry
        .add(RenderHookRegistration::html(
            FormHook::InfolistBefore,
            |ctx| {
                assert_eq!(
                    ctx.record().and_then(|r| r.get("email")),
                    Some(&json!("a@b.c"))
                );
                marker("infolist-before")
            },
        ))
        .add(RenderHookRegistration::html(
            FormHook::InfolistAfter,
            |ctx| {
                assert!(matches!(
                    ctx.payload,
                    HookPayload::Infolist { record: Some(_) }
                ));
                marker("infolist-after")
            },
        ));
    let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::View, None);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let render_ctx = RenderCtx::new("infolist-hooks", 0).with_hook_runtime(runtime);
    let holder = Render::new(json!({}));
    let ctx = holder.ctx().with_render_ctx(&render_ctx);

    let html = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email"))
        .render_schema(&ctx)
        .into_string();

    let before = html
        .find("data-hook=\"infolist-before\"")
        .expect("infolist before");
    let dl_open = html.find("<dl class=\"kxed-infolist\"").expect("dl open");
    let dl_close = html.find("</dl>").expect("dl close");
    let after = html
        .find("data-hook=\"infolist-after\"")
        .expect("infolist after");
    assert!(before < dl_open && dl_open < dl_close && dl_close < after);
}

#[test]
fn infolist_hooks_respect_scope_and_keep_dom_identical_when_unused() {
    let holder = Render::new(json!({}));
    let baseline = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email"))
        .render_schema(&holder.ctx())
        .into_string();

    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let empty_rctx = RenderCtx::new("infolist-zero", 0).with_hook_runtime(empty_rt);
    let with_empty = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email"))
        .render_schema(&holder.ctx().with_render_ctx(&empty_rctx))
        .into_string();
    assert_eq!(baseline, with_empty);

    let mut registry = RenderHookRegistry::new();
    registry
        .add(
            RenderHookRegistration::html(FormHook::InfolistBefore, |_| marker("users-view")).scope(
                HookScope::all([
                    HookScope::resource("users"),
                    HookScope::ResourcePage(HookResourcePageKind::View),
                ]),
            ),
        )
        .add(
            RenderHookRegistration::html(FormHook::InfolistBefore, |_| marker("orders-only"))
                .scope(HookScope::resource("orders")),
        );
    let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::View, None);
    let rt = RenderHookRuntime::new(&registry, ambient);
    let rctx = RenderCtx::new("infolist-scope", 0).with_hook_runtime(rt);
    let html = Infolist::make(json!({"email": "a@b.c"}))
        .entry(TextEntry::make("email"))
        .render_schema(&holder.ctx().with_render_ctx(&rctx))
        .into_string();
    assert!(html.contains("data-hook=\"users-view\""));
    assert!(!html.contains("data-hook=\"orders-only\""));
}

#[test]
fn sdui_render_form_mounts_all_six_form_hooks_in_order_and_respects_scope() {
    let build = |ctx: &RenderCtx<'_>| {
        render_form(
            ctx,
            Schema::new().component(TextInput::make("title")),
            Button::make("Save"),
            Some(Link::make("Cancel", "/users")),
        )
        .into_string()
    };

    let base_ctx = RenderCtx::new("form-base", 0);
    let baseline = build(&base_ctx);

    let empty_registry = RenderHookRegistry::new();
    let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
    let empty_ctx = RenderCtx::new("form-base", 0).with_hook_runtime(empty_rt);
    assert_eq!(baseline, build(&empty_ctx));

    let mut registry = RenderHookRegistry::new();
    for (slot, tag) in [
        (FormHook::FieldsBefore, "fields-before"),
        (FormHook::FieldsAfter, "fields-after"),
        (FormHook::ActionsBefore, "actions-before"),
        (FormHook::ActionsStart, "actions-start"),
        (FormHook::ActionsEnd, "actions-end"),
        (FormHook::ActionsAfter, "actions-after"),
    ] {
        registry.add(RenderHookRegistration::html(slot, move |ctx| {
            assert!(matches!(
                ctx.payload,
                HookPayload::Form {
                    operation: "create",
                    is_dirty: false,
                }
            ));
            marker(tag)
        }));
    }
    registry.add(
        RenderHookRegistration::html(FormHook::FieldsBefore, |_| marker("wrong-scope"))
            .scope(HookScope::resource("orders")),
    );

    let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::Create, None);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("form-hooks", 0).with_hook_runtime(runtime);
    let html = build(&ctx);

    assert!(!html.contains("data-hook=\"wrong-scope\""));
    let ordered = [
        "data-hook=\"fields-before\"",
        "name=\"title\"",
        "data-hook=\"fields-after\"",
        "data-hook=\"actions-before\"",
        "class=\"kxed-resource-form-actions\"",
        "data-hook=\"actions-start\"",
        "Save",
        "Cancel",
        "data-hook=\"actions-end\"",
        "data-hook=\"actions-after\"",
    ];
    let mut last = 0usize;
    for needle in ordered {
        let pos = html
            .find(needle)
            .unwrap_or_else(|| panic!("missing `{needle}` in rendered form:\n{html}"));
        assert!(pos >= last, "expected `{needle}` after previous marker");
        last = pos;
    }
}
