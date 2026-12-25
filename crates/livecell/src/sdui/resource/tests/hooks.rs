use crate::hooks::{
    HookAmbient, PageHook, RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
};
use crate::sdui::{RenderCtx, RenderSsrExt, ResourcePage};

#[test]
fn resource_page_renders_page_and_header_hooks_and_lifts_empty_actions_guard() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        PageHook::PageStart,
        |_| "[page-start]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::PageEnd,
        |_| "[page-end]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::HeaderBefore,
        |_| "[hdr-before]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::HeaderAfter,
        |_| "[hdr-after]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::HeaderActionsBefore,
        |_| "[act-before]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::HeaderActionsAfter,
        |_| "[act-after]",
    ));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    // actions 为空，但 HeaderActionsBefore/After 非空，应放开守卫渲染容器
    let html = ResourcePage::make("Orders")
        .render(ctx, "[body]")
        .render_to_string();

    let p_start = html.find("[page-start]").expect("PageStart");
    let h_before = html.find("[hdr-before]").expect("HeaderBefore");
    let header_tag = html.find("<header").expect("header");
    let actions_div = html
        .find("kxed-resource-page-actions")
        .expect("empty actions guard lifted");
    let a_before = html.find("[act-before]").expect("HeaderActionsBefore");
    let a_after = html.find("[act-after]").expect("HeaderActionsAfter");
    let h_after = html.find("[hdr-after]").expect("HeaderAfter");
    let body = html.find("[body]").expect("body");
    let p_end = html.find("[page-end]").expect("PageEnd");

    assert!(p_start < h_before && h_before < header_tag);
    assert!(header_tag < actions_div && actions_div < a_before && a_before < a_after);
    assert!(a_after < h_after && h_after < body && body < p_end);
}

#[test]
fn embedded_resource_page_has_no_heading_and_no_header_without_actions() {
    let ctx = RenderCtx::new("test", 0);
    let html = ResourcePage::make("Orders")
        .embedded()
        .render(ctx, "[body]")
        .render_to_string();
    assert!(!html.contains("<h1") && !html.contains("<header"), "{html}");
    assert!(html.contains("[body]"), "{html}");
}

#[test]
fn resource_page_zero_cost_omits_actions_container_when_unused() {
    let ctx = RenderCtx::new("test", 0);
    let html = ResourcePage::make("Orders")
        .render(ctx, "[body]")
        .render_to_string();
    assert!(!html.contains("kxed-resource-page-actions"), "{html}");
}

#[test]
fn resource_page_render_outcome_fires_error_page_and_page_hooks_without_header() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        PageHook::PageStart,
        |_| "[page-start]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::PageEnd,
        |_| "[page-end]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::ErrorPageBefore,
        |_| "[err-before]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::ErrorPageAfter,
        |_| "[err-after]",
    ));
    registry.add(RenderHookRegistration::view(
        PageHook::HeaderBefore,
        |_| "[hdr-should-not-render]",
    ));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new().with_status_code(Some(404)));
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = ResourcePage::make("Orders")
        .render_outcome(ctx, "[404-view]")
        .render_to_string();

    assert!(!html.contains("[hdr-should-not-render]"), "{html}");
    assert!(!html.contains("<header"), "{html}");
    let p_start = html.find("[page-start]").expect("PageStart");
    let e_before = html.find("[err-before]").expect("ErrorPageBefore");
    let body = html.find("[404-view]").expect("body");
    let e_after = html.find("[err-after]").expect("ErrorPageAfter");
    let p_end = html.find("[page-end]").expect("PageEnd");
    assert!(p_start < e_before && e_before < body && body < e_after && e_after < p_end);
}
