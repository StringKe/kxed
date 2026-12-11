use super::*;
use crate::{Html, RenderCtx};
use serde_json::json;
use std::collections::HashSet;

#[test]
fn all_112_builtin_slots_are_distinct_and_from_conversions_work() {
    let slots: Vec<RenderHookSlot> = vec![
        DocumentHook::HeadStart.into(),
        DocumentHook::HeadEnd.into(),
        DocumentHook::StylesBefore.into(),
        DocumentHook::StylesAfter.into(),
        DocumentHook::ScriptsBefore.into(),
        DocumentHook::ScriptsAfter.into(),
        DocumentHook::BodyStart.into(),
        DocumentHook::BodyEnd.into(),
        ShellHook::LayoutStart.into(),
        ShellHook::LayoutEnd.into(),
        ShellHook::TopbarBefore.into(),
        ShellHook::TopbarAfter.into(),
        ShellHook::TopbarStart.into(),
        ShellHook::TopbarLogoBefore.into(),
        ShellHook::TopbarLogoAfter.into(),
        ShellHook::TopbarEndStart.into(),
        ShellHook::TopbarEnd.into(),
        ShellHook::GlobalSearchBefore.into(),
        ShellHook::GlobalSearchAfter.into(),
        ShellHook::TenantMenuBefore.into(),
        ShellHook::TenantMenuAfter.into(),
        ShellHook::UserMenuBefore.into(),
        ShellHook::UserMenuAfter.into(),
        ShellHook::UserMenuProfileBefore.into(),
        ShellHook::UserMenuProfileAfter.into(),
        ShellHook::TopNavStart.into(),
        ShellHook::TopNavEnd.into(),
        ShellHook::TabsBarBefore.into(),
        ShellHook::TabsBarAfter.into(),
        ShellHook::SidebarStart.into(),
        ShellHook::SidebarLogoBefore.into(),
        ShellHook::SidebarLogoAfter.into(),
        ShellHook::SidebarNavStart.into(),
        ShellHook::SidebarNavEnd.into(),
        ShellHook::SidebarFooter.into(),
        ShellHook::Footer.into(),
        PageHook::ContentBefore.into(),
        PageHook::ContentAfter.into(),
        PageHook::PageStart.into(),
        PageHook::PageEnd.into(),
        PageHook::HeaderBefore.into(),
        PageHook::HeaderAfter.into(),
        PageHook::HeaderActionsBefore.into(),
        PageHook::HeaderActionsAfter.into(),
        PageHook::SubNavigationBefore.into(),
        PageHook::SubNavigationAfter.into(),
        PageHook::SimplePageStart.into(),
        PageHook::SimplePageEnd.into(),
        PageHook::ErrorPageBefore.into(),
        PageHook::ErrorPageAfter.into(),
        AccountHook::PageBefore.into(),
        AccountHook::PageAfter.into(),
        AccountHook::FormBefore.into(),
        AccountHook::FormAfter.into(),
        AccountHook::FormActionsBefore.into(),
        AccountHook::FormActionsAfter.into(),
        AccountHook::WorkspaceNavBefore.into(),
        AccountHook::WorkspaceNavAfter.into(),
        ResourceHook::ListBefore.into(),
        ResourceHook::ListHeaderWidgetsAfter.into(),
        ResourceHook::ListAfter.into(),
        ResourceHook::CreateFormBefore.into(),
        ResourceHook::CreateFormAfter.into(),
        ResourceHook::EditFormBefore.into(),
        ResourceHook::EditFormAfter.into(),
        ResourceHook::ViewBefore.into(),
        ResourceHook::ViewDetailAfter.into(),
        ResourceHook::ViewAfter.into(),
        ResourceHook::RelationsBefore.into(),
        ResourceHook::RelationsTabsStart.into(),
        ResourceHook::RelationsTabsEnd.into(),
        ResourceHook::RelationsAfter.into(),
        TableHook::WrapBefore.into(),
        TableHook::WrapAfter.into(),
        TableHook::TabsBefore.into(),
        TableHook::TabsAfter.into(),
        TableHook::ToolbarStart.into(),
        TableHook::ToolbarSearchBefore.into(),
        TableHook::ToolbarSearchAfter.into(),
        TableHook::ToolbarEnd.into(),
        TableHook::FilterIndicatorsBefore.into(),
        TableHook::FilterIndicatorsAfter.into(),
        TableHook::SelectionBarActionsBefore.into(),
        TableHook::SelectionBarActionsAfter.into(),
        TableHook::ContentBefore.into(),
        TableHook::ContentAfter.into(),
        TableHook::EmptyStateActionsBefore.into(),
        TableHook::PaginationBefore.into(),
        FormHook::FieldsBefore.into(),
        FormHook::FieldsAfter.into(),
        FormHook::ActionsBefore.into(),
        FormHook::ActionsStart.into(),
        FormHook::ActionsEnd.into(),
        FormHook::ActionsAfter.into(),
        FormHook::InfolistBefore.into(),
        FormHook::InfolistAfter.into(),
        DashboardHook::FiltersBefore.into(),
        DashboardHook::FiltersAfter.into(),
        DashboardHook::HeaderWidgetsBefore.into(),
        DashboardHook::HeaderWidgetsAfter.into(),
        DashboardHook::FooterWidgetsBefore.into(),
        DashboardHook::FooterWidgetsAfter.into(),
        DashboardHook::WidgetBodyBefore.into(),
        DashboardHook::WidgetFooterAfter.into(),
        OverlayHook::ModalBodyBefore.into(),
        OverlayHook::ModalBodyAfter.into(),
        OverlayHook::ModalFooterBefore.into(),
        OverlayHook::ModalFooterAfter.into(),
        OverlayHook::DrawerBodyBefore.into(),
        OverlayHook::DrawerBodyAfter.into(),
        OverlayHook::NotificationListBefore.into(),
        OverlayHook::NotificationItemAfter.into(),
    ];
    let unique: HashSet<_> = slots.iter().cloned().collect();
    assert_eq!(slots.len(), 112);
    assert_eq!(unique.len(), 112);
    assert_eq!(slots.iter().filter(|slot| slot.is_document()).count(), 8);
    assert_eq!(
        RenderHookSlot::custom("billing:invoice.summary.after"),
        RenderHookSlot::Custom("billing:invoice.summary.after".into())
    );
}

#[test]
fn scope_matching_and_subdomain_ambient_overrides_work() {
    let base = HookAmbient::new()
        .with_panel("admin")
        .with_layout(HookLayoutKind::PanelSide)
        .with_route_path("/admin/orders?page=2")
        .with_resource("orders", HookResourcePageKind::Edit, None)
        .with_status_code(Some(403));

    assert!(HookScope::Global.matches(&base));
    assert!(HookScope::panel("admin").matches(&base));
    assert!(HookScope::Layout(HookLayoutKind::PanelSide).matches(&base));
    assert!(HookScope::resource("orders").matches(&base));
    assert!(HookScope::ResourcePage(HookResourcePageKind::Edit).matches(&base));
    assert!(HookScope::route_prefix("/admin").matches(&base));
    assert!(HookScope::route_prefix("/admin/orders").matches(&base));
    assert!(!HookScope::route_prefix("/admin/ord").matches(&base));
    assert!(HookScope::StatusError.matches(&base));
    assert!(HookScope::StatusCode(403).matches(&base));
    assert!(!HookScope::StatusCode(404).matches(&base));

    let composite = HookScope::all([
        HookScope::panel("admin"),
        HookScope::any([
            HookScope::resource("orders"),
            HookScope::resource("invoices"),
        ]),
        HookScope::negated(HookScope::ResourcePage(HookResourcePageKind::List)),
    ]);
    assert!(composite.matches(&base));

    let child = base
        .with_resource("order_items", HookResourcePageKind::List, Some("ord_1"))
        .with_widget("kpi_revenue")
        .with_account_page(HookAccountPageKind::Login);
    assert!(!HookScope::resource("orders").matches(&child));
    assert!(HookScope::resource("order_items").matches(&child));
    assert_eq!(child.parent_id, Some("ord_1"));
    assert!(HookScope::widget("kpi_revenue").matches(&child));
    assert!(HookScope::AccountPage(HookAccountPageKind::Login).matches(&child));
}

#[test]
fn registry_orders_by_weight_and_seq_and_merges_pre_rendered_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(
        RenderHookRegistration::html(AccountHook::PageBefore, |_| {
            Html::dangerously_from_raw("[sync-0-a]")
        })
        .id("sync-0-a"),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::PageBefore, |_| {
            Html::dangerously_from_raw("[sync-neg]")
        })
        .weight(-10),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::PageBefore, |_| {
            Html::dangerously_from_raw("[sync-0-b]")
        })
        .weight(0),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::PageBefore, |_| {
            Html::dangerously_from_raw("[filtered-out]")
        })
        .when(|_| false),
    );

    let pre = [
        PreRenderedHook::new(
            AccountHook::PageBefore,
            0,
            1,
            Html::dangerously_from_raw("[async-0]"),
        ),
        PreRenderedHook::new(
            AccountHook::PageBefore,
            -20,
            5,
            Html::dangerously_from_raw("[async-first]"),
        ),
        PreRenderedHook::new(
            AccountHook::PageAfter,
            0,
            0,
            Html::dangerously_from_raw("[other-slot]"),
        ),
    ];

    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Profile);
    let runtime = RenderHookRuntime::new(&registry, ambient).with_pre_rendered(&pre);
    let ctx = RenderCtx::new("account", 0).with_hook_runtime(runtime);
    let rendered = ctx.render_hook(
        AccountHook::PageBefore,
        HookPayload::Account {
            base: "/account",
            csrf: "tok",
        },
    );
    let joined: String = rendered.into_iter().map(Html::into_string).collect();
    assert_eq!(
        joined,
        "[async-first][sync-neg][sync-0-a][async-0][sync-0-b]"
    );
}

#[test]
fn empty_runtime_and_record_payload_and_single_item_fast_paths_work() {
    let bare_ctx = RenderCtx::new("bare", 0);
    assert!(!bare_ctx.has_hook(ShellHook::Footer));
    assert!(bare_ctx
        .render_hook(ShellHook::Footer, HookPayload::Shell)
        .is_empty());
    assert!(bare_ctx
        .render_hook_html(ShellHook::Footer, HookPayload::Shell)
        .is_none());

    let mut registry = RenderHookRegistry::new();
    assert!(!registry.has_any_document_hook());
    registry.add(
        RenderHookRegistration::new(ResourceHook::EditFormBefore, |ctx| {
            let id = ctx.record()?.get("id")?.as_str()?;
            Some(Html::text(id))
        })
        .scope(HookScope::resource("orders")),
    );
    assert!(!registry.has_any_document_hook());
    assert!(registry.has_slot(&ResourceHook::EditFormBefore.into()));
    assert!(!registry.has_slot(&ResourceHook::EditFormAfter.into()));

    let record = json!({ "id": "ord_42" });
    let ambient = HookAmbient::new().with_resource("orders", HookResourcePageKind::Edit, None);
    let ctx =
        RenderCtx::new("edit", 1).with_hook_runtime(RenderHookRuntime::new(&registry, ambient));
    let html = ctx
        .render_hook_html(
            ResourceHook::EditFormBefore,
            HookPayload::Resource {
                record: Some(&record),
            },
        )
        .expect("single hook html");
    assert_eq!(html.into_string(), "ord_42");

    let sub_ctx =
        ctx.with_hook_ambient(ambient.with_resource("other", HookResourcePageKind::Edit, None));
    assert!(sub_ctx
        .render_hook_html(
            ResourceHook::EditFormBefore,
            HookPayload::Resource {
                record: Some(&record),
            },
        )
        .is_none());
}
