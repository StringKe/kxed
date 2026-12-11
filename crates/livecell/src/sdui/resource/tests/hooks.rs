use crate::hooks::{
    HookAmbient, PageHook, RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
};
use crate::sdui::{Html, RenderCtx, ResourcePage};

#[test]
fn resource_page_renders_page_and_header_hooks_and_lifts_empty_actions_guard() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(PageHook::PageStart, |_| {
        Html::text("[page-start]")
    }));
    registry.add(RenderHookRegistration::html(PageHook::PageEnd, |_| {
        Html::text("[page-end]")
    }));
    registry.add(RenderHookRegistration::html(PageHook::HeaderBefore, |_| {
        Html::text("[hdr-before]")
    }));
    registry.add(RenderHookRegistration::html(PageHook::HeaderAfter, |_| {
        Html::text("[hdr-after]")
    }));
    registry.add(RenderHookRegistration::html(
        PageHook::HeaderActionsBefore,
        |_| Html::text("[act-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        PageHook::HeaderActionsAfter,
        |_| Html::text("[act-after]"),
    ));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    // actions 为空，但 HeaderActionsBefore/After 非空，应放开守卫渲染容器
    let html = ResourcePage::make("Orders")
        .render(&ctx, Html::text("[body]"))
        .__rendered()
        .to_string();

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
fn resource_page_zero_cost_omits_actions_container_when_unused() {
    let ctx = RenderCtx::new("test", 0);
    let html = ResourcePage::make("Orders")
        .render(&ctx, Html::text("[body]"))
        .__rendered()
        .to_string();
    assert!(!html.contains("kxed-resource-page-actions"), "{html}");
}

#[test]
fn resource_page_render_outcome_fires_error_page_and_page_hooks_without_header() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(PageHook::PageStart, |_| {
        Html::text("[page-start]")
    }));
    registry.add(RenderHookRegistration::html(PageHook::PageEnd, |_| {
        Html::text("[page-end]")
    }));
    registry.add(RenderHookRegistration::html(
        PageHook::ErrorPageBefore,
        |_| Html::text("[err-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        PageHook::ErrorPageAfter,
        |_| Html::text("[err-after]"),
    ));
    registry.add(RenderHookRegistration::html(PageHook::HeaderBefore, |_| {
        Html::text("[hdr-should-not-render]")
    }));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new().with_status_code(Some(404)));
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = ResourcePage::make("Orders")
        .render_outcome(&ctx, Html::text("[404-view]"))
        .__rendered()
        .to_string();

    assert!(!html.contains("[hdr-should-not-render]"), "{html}");
    assert!(!html.contains("<header"), "{html}");
    let p_start = html.find("[page-start]").expect("PageStart");
    let e_before = html.find("[err-before]").expect("ErrorPageBefore");
    let body = html.find("[404-view]").expect("body");
    let e_after = html.find("[err-after]").expect("ErrorPageAfter");
    let p_end = html.find("[page-end]").expect("PageEnd");
    assert!(p_start < e_before && e_before < body && body < e_after && e_after < p_end);
}
