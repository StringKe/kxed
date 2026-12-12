use super::admin_navigation;
use crate::hooks::{
    HookAmbient, HookLayoutKind, PageHook, RenderHookRegistry, RenderHookRuntime, ShellHook,
};
use crate::sdui::panel::{
    AppLayout, Brand, NavigationItem, NavigationMode, PageHeader, PageLayout, PanelLayout,
    SubNavigation, ThemeSwitch,
};
use crate::sdui::{RenderCtx, RenderOperation, Schema, SchemaNode, SchemaRender, Viewer};
use serde_json::Value;

fn render_with_hooks(
    registry: &RenderHookRegistry,
    ambient: HookAmbient<'_>,
    render: impl FnOnce(&RenderCtx<'_>) -> String,
) -> String {
    let state = Value::Null;
    let viewer = Viewer::authenticated("alice");
    let base = RenderCtx::new("test-panel-hooks", 0);
    let ctx = base
        .with_schema(&state, &viewer, RenderOperation::Direct)
        .with_hook_runtime(RenderHookRuntime::new(registry, ambient));
    render(&ctx)
}

fn tag_registry() -> RenderHookRegistry {
    let mut registry = RenderHookRegistry::new();
    let shell_slots = [
        (ShellHook::LayoutStart, "H_LAYOUT_START"),
        (ShellHook::LayoutEnd, "H_LAYOUT_END"),
        (ShellHook::TopbarBefore, "H_TOPBAR_BEFORE"),
        (ShellHook::TopbarAfter, "H_TOPBAR_AFTER"),
        (ShellHook::TopbarStart, "H_TOPBAR_START"),
        (ShellHook::TopbarLogoBefore, "H_TOPBAR_LOGO_BEFORE"),
        (ShellHook::TopbarLogoAfter, "H_TOPBAR_LOGO_AFTER"),
        (ShellHook::TopbarEndStart, "H_TOPBAR_END_START"),
        (ShellHook::TopbarEnd, "H_TOPBAR_END"),
        (ShellHook::TopNavStart, "H_TOPNAV_START"),
        (ShellHook::TopNavEnd, "H_TOPNAV_END"),
        (ShellHook::TabsBarBefore, "H_TABS_BEFORE"),
        (ShellHook::TabsBarAfter, "H_TABS_AFTER"),
        (ShellHook::SidebarStart, "H_SIDEBAR_START"),
        (ShellHook::SidebarLogoBefore, "H_SIDEBAR_LOGO_BEFORE"),
        (ShellHook::SidebarLogoAfter, "H_SIDEBAR_LOGO_AFTER"),
        (ShellHook::SidebarNavStart, "H_SIDEBAR_NAV_START"),
        (ShellHook::SidebarNavEnd, "H_SIDEBAR_NAV_END"),
        (ShellHook::SidebarFooter, "H_SIDEBAR_FOOTER"),
        (ShellHook::Footer, "H_FOOTER"),
    ];
    for (slot, marker) in shell_slots {
        registry.register(slot, move |_, sink| sink.buf.push_static(marker));
    }
    let page_slots = [
        (PageHook::ContentBefore, "H_CONTENT_BEFORE"),
        (PageHook::ContentAfter, "H_CONTENT_AFTER"),
        (PageHook::PageStart, "H_PAGE_START"),
        (PageHook::PageEnd, "H_PAGE_END"),
        (PageHook::HeaderBefore, "H_HEADER_BEFORE"),
        (PageHook::HeaderAfter, "H_HEADER_AFTER"),
        (PageHook::HeaderActionsBefore, "H_HEADER_ACTIONS_BEFORE"),
        (PageHook::HeaderActionsAfter, "H_HEADER_ACTIONS_AFTER"),
        (PageHook::SubNavigationBefore, "H_SUBNAV_BEFORE"),
        (PageHook::SubNavigationAfter, "H_SUBNAV_AFTER"),
    ];
    for (slot, marker) in page_slots {
        registry.register(slot, move |_, sink| sink.buf.push_static(marker));
    }
    registry
}

fn assert_order(html: &str, markers: &[&str]) {
    let mut cursor = 0;
    for marker in markers {
        let offset = html[cursor..].find(marker).unwrap_or_else(|| {
            panic!("missing marker `{marker}` after offset {cursor} in:\n{html}")
        });
        cursor += offset + marker.len();
    }
}

#[test]
fn page_layout_wires_shell_and_page_hooks_with_footer_outside_main() {
    let registry = tag_registry();
    let html = render_with_hooks(
        &registry,
        HookAmbient::new().with_layout(HookLayoutKind::Page),
        |ctx| {
            ctx.render_to_string(
                PageLayout::make()
                    .brand(Brand::make("Acme"))
                    .header_end(SchemaNode::view("HEADER_END_ITEM"))
                    .theme_switch(ThemeSwitch::make())
                    .heading("Landing")
                    .child(SchemaNode::view("BODY_TEXT"))
                    .footer(SchemaNode::view("EXPLICIT_FOOTER")),
            )
        },
    );
    assert_order(
        &html,
        &[
            "H_LAYOUT_START",
            "H_TOPBAR_BEFORE",
            "<header class=\"kxed-page-header\"",
            "H_TOPBAR_START",
            "H_TOPBAR_LOGO_BEFORE",
            "Acme",
            "H_TOPBAR_LOGO_AFTER",
            "H_TOPBAR_END_START",
            "HEADER_END_ITEM",
            "kxed-theme-switch",
            "H_TOPBAR_END",
            "</header>",
            "H_TOPBAR_AFTER",
            "<main ",
            "H_CONTENT_BEFORE",
            "H_PAGE_START",
            "H_HEADER_BEFORE",
            "Landing",
            "kxed-panel-header-actions",
            "H_HEADER_ACTIONS_BEFORE",
            "H_HEADER_ACTIONS_AFTER",
            "H_HEADER_AFTER",
            "BODY_TEXT",
            "H_PAGE_END",
            "H_CONTENT_AFTER",
            "</main>",
            "<footer class=\"kxed-page-footer\">",
            "EXPLICIT_FOOTER",
            "H_FOOTER",
            "</footer>",
            "H_LAYOUT_END",
        ],
    );
}

#[test]
fn app_layout_renders_footer_outside_main_and_wraps_sub_navigation() {
    let registry = tag_registry();
    let sub_nav = SubNavigation::make("/account/profile")
        .item(NavigationItem::make("Profile", "/account/profile"));
    let html = render_with_hooks(
        &registry,
        HookAmbient::new().with_layout(HookLayoutKind::App),
        |ctx| {
            ctx.render_to_string(
                AppLayout::make()
                    .brand(Brand::make("Acme"))
                    .topbar_end(SchemaNode::view("TOPBAR_ITEM"))
                    .sub_navigation(sub_nav)
                    .heading("Profile")
                    .child(SchemaNode::view("APP_BODY")),
            )
        },
    );
    assert_order(
        &html,
        &[
            "H_LAYOUT_START",
            "H_TOPBAR_BEFORE",
            "H_TOPBAR_START",
            "H_TOPBAR_LOGO_BEFORE",
            "Acme",
            "H_TOPBAR_LOGO_AFTER",
            "H_TOPBAR_END_START",
            "TOPBAR_ITEM",
            "kxed-theme-switch",
            "H_TOPBAR_END",
            "H_TOPBAR_AFTER",
            "<main ",
            "H_SUBNAV_BEFORE",
            "kxed-subnav",
            "H_SUBNAV_AFTER",
            "H_CONTENT_BEFORE",
            "H_PAGE_START",
            "H_HEADER_BEFORE",
            "Profile",
            "H_HEADER_ACTIONS_BEFORE",
            "H_HEADER_ACTIONS_AFTER",
            "H_HEADER_AFTER",
            "APP_BODY",
            "H_PAGE_END",
            "H_CONTENT_AFTER",
            "</main>",
            "<footer class=\"kxed-page-footer\">",
            "H_FOOTER",
            "</footer>",
            "H_LAYOUT_END",
        ],
    );
}

#[test]
fn panel_layout_side_top_and_mix_wire_sidebar_topnav_tabs_and_footer() {
    let registry = tag_registry();
    let nav = admin_navigation().resolve_public("/orders");

    let side_html = render_with_hooks(
        &registry,
        HookAmbient::new().with_layout(HookLayoutKind::PanelSide),
        |ctx| {
            ctx.render_to_string(
                PanelLayout::make()
                    .brand(Brand::make("Acme"))
                    .navigation(nav.clone())
                    .tabs_bar()
                    .child(SchemaNode::view("SIDE_BODY")),
            )
        },
    );
    assert_order(
        &side_html,
        &[
            "H_LAYOUT_START",
            "<aside ",
            "H_SIDEBAR_START",
            "H_SIDEBAR_LOGO_BEFORE",
            "Acme",
            "H_SIDEBAR_LOGO_AFTER",
            "H_SIDEBAR_NAV_START",
            "H_SIDEBAR_NAV_END",
            "kxed-panel-sidebar-footer",
            "H_SIDEBAR_FOOTER",
            "</aside>",
            "H_TOPBAR_BEFORE",
            "H_TOPBAR_END_START",
            "H_TOPBAR_END",
            "H_TOPBAR_AFTER",
            "H_TABS_BEFORE",
            "kxed-panel-tabs",
            "H_TABS_AFTER",
            "<main ",
            "SIDE_BODY",
            "</main>",
            "<footer class=\"kxed-page-footer\">",
            "H_FOOTER",
            "</footer>",
            "H_LAYOUT_END",
        ],
    );

    for (mode, kind) in [
        (NavigationMode::Top, HookLayoutKind::PanelTop),
        (NavigationMode::Mix, HookLayoutKind::PanelMix),
    ] {
        let html = render_with_hooks(&registry, HookAmbient::new().with_layout(kind), |ctx| {
            ctx.render_to_string(
                PanelLayout::make()
                    .navigation_mode(mode)
                    .brand(Brand::make("Acme"))
                    .navigation(nav.clone())
                    .tabs_bar()
                    .child(SchemaNode::view("MODE_BODY")),
            )
        });
        assert_order(
            &html,
            &[
                "H_TOPBAR_BEFORE",
                "H_TOPBAR_LOGO_BEFORE",
                "Acme",
                "H_TOPBAR_LOGO_AFTER",
                "H_TOPNAV_START",
                "kxed-topnav-list",
                "H_TOPNAV_END",
                "H_TOPBAR_END_START",
                "H_TOPBAR_END",
                "H_TOPBAR_AFTER",
                "H_TABS_BEFORE",
                "kxed-panel-tabs",
                "H_TABS_AFTER",
                "</main>",
                "<footer class=\"kxed-page-footer\">",
                "H_FOOTER",
                "</footer>",
            ],
        );
    }
}

#[test]
fn page_start_and_end_skip_when_ambient_has_inner_page() {
    let registry = tag_registry();
    let html = render_with_hooks(
        &registry,
        HookAmbient::new()
            .with_layout(HookLayoutKind::PanelSide)
            .with_inner_page(true),
        |ctx| {
            ctx.render_to_string(
                PanelLayout::make()
                    .brand(Brand::make("Acme"))
                    .child(SchemaNode::view("INNER_RESOURCE_PAGE")),
            )
        },
    );
    assert!(html.contains("H_CONTENT_BEFORE"), "{html}");
    assert!(html.contains("H_CONTENT_AFTER"), "{html}");
    assert!(!html.contains("H_PAGE_START"), "{html}");
    assert!(!html.contains("H_PAGE_END"), "{html}");
}

#[test]
fn page_header_renders_actions_container_when_only_hooks_are_registered() {
    let mut registry = RenderHookRegistry::new();
    registry.register(PageHook::HeaderBefore, |_, sink| {
        sink.buf.push_static("HDR_BEFORE");
    });
    registry.register(PageHook::HeaderAfter, |_, sink| {
        sink.buf.push_static("HDR_AFTER");
    });
    registry.register(PageHook::HeaderActionsBefore, |_, sink| {
        sink.buf.push_static("ACT_BEFORE");
    });
    registry.register(PageHook::HeaderActionsAfter, |_, sink| {
        sink.buf.push_static("ACT_AFTER");
    });
    let html = render_with_hooks(&registry, HookAmbient::new(), |ctx| {
        ctx.render_to_string(Schema::new().component(PageHeader::make("Orders")))
    });
    assert_order(
        &html,
        &[
            "HDR_BEFORE",
            "<header class=\"kxed-panel-header\">",
            "Orders",
            "<div class=\"kxed-panel-header-actions\">",
            "ACT_BEFORE",
            "ACT_AFTER",
            "</div>",
            "</header>",
            "HDR_AFTER",
        ],
    );

    let empty = PageHeader::make("Orders").render_to_string();
    assert!(!empty.contains("kxed-panel-header-actions"), "{empty}");
}
