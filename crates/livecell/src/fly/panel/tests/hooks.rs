use super::{Access, Counter};
use crate::fly::panel::{collect_shells, AccountLinks, FrameVisit, Panel, PanelAccess};
use crate::fly::resource::tests::support::Notes;
use crate::hooks::{
    DocumentHook, HookLayoutKind, HookScope, PageHook, RenderHookRegistration, ShellHook,
};
use crate::page::Layout as DocumentLayout;
use crate::sdui::{
    Language, LiveComponent, LivecellRuntime, RenderCtx, RenderSink, Viewer, ViewerProfile,
    ViewerTenant,
};
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

struct MenuAccess;

impl PanelAccess for MenuAccess {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: "/account/profile".to_string(),
            sessions: "/account/sessions".to_string(),
            logout: "/account/logout".to_string(),
            tenant: "/account/tenant".to_string(),
            stop_impersonating: "/account/stop-impersonating".to_string(),
        })
    }

    async fn profile(&self, _: &Viewer) -> Result<ViewerProfile, String> {
        Ok(ViewerProfile {
            display_name: Some("Alice".to_string()),
            menu_tenants: vec![
                ViewerTenant::new("t1", "Acme").with_current(true),
                ViewerTenant::new("t2", "Beta"),
            ],
            ..ViewerProfile::default()
        })
    }
}

struct InspectRuntimePage;

impl LiveComponent for InspectRuntimePage {
    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(rt) = ctx.hook_runtime() else {
            sink.buf.push_static("NO_RUNTIME");
            return;
        };
        let ambient = rt.ambient();
        sink.buf.push_escaped(&format!(
            "RUNTIME_OK:{}:{:?}:{}:{}",
            ambient.panel_id.unwrap_or(""),
            ambient.layout,
            ambient.route_path,
            ambient.has_inner_page
        ));
    }
}

#[tokio::test]
async fn panel_injects_hook_runtime_before_inner_render_and_orders_topbar_and_footer() {
    let runtime = LivecellRuntime::default();
    let panel = Panel::new("admin", "/admin", Arc::new(MenuAccess))
        .with_global_search()
        .resource(Notes::seed())
        .page("inspect", "Inspect", || InspectRuntimePage)
        .with_render_hook(ShellHook::TopbarEndStart, |_, sink| {
            sink.buf.push_static("T_END_START");
        })
        .with_render_hook(ShellHook::GlobalSearchBefore, |_, sink| {
            sink.buf.push_static("T_SEARCH_BEFORE");
        })
        .with_render_hook(ShellHook::GlobalSearchAfter, |_, sink| {
            sink.buf.push_static("T_SEARCH_AFTER");
        })
        .with_render_hook(ShellHook::TenantMenuBefore, |_, sink| {
            sink.buf.push_static("T_TENANT_BEFORE");
        })
        .with_render_hook(ShellHook::TenantMenuAfter, |_, sink| {
            sink.buf.push_static("T_TENANT_AFTER");
        })
        .with_render_hook(ShellHook::UserMenuBefore, |_, sink| {
            sink.buf.push_static("T_USER_BEFORE");
        })
        .with_render_hook(ShellHook::UserMenuAfter, |_, sink| {
            sink.buf.push_static("T_USER_AFTER");
        })
        .with_render_hook(ShellHook::TopbarEnd, |_, sink| {
            sink.buf.push_static("T_END_TRUE");
        })
        .with_render_hook(ShellHook::Footer, |_, sink| {
            sink.buf.push_static("T_PANEL_FOOTER");
        })
        .with_render_hook(PageHook::PageStart, |_, sink| {
            sink.buf.push_static("T_PAGE_START");
        })
        .with_render_hook(PageHook::PageEnd, |_, sink| {
            sink.buf.push_static("T_PAGE_END");
        })
        .with_render_hook_registration(
            RenderHookRegistration::new(PageHook::ErrorPageBefore, |_, sink| {
                sink.buf.push_static("T_ERROR_BEFORE");
            })
            .scope(HookScope::StatusError),
        )
        .with_render_hook_registration(
            RenderHookRegistration::new(PageHook::ErrorPageAfter, |_, sink| {
                sink.buf.push_static("T_ERROR_AFTER");
            })
            .scope(HookScope::StatusError),
        )
        .with_render_hook(DocumentHook::HeadEnd, |_, sink| {
            sink.render(kxed_view::view! {
                <meta name="x-panel-hook" content="ok">
            });
        });

    let doc_layout = DocumentLayout::new().with_render_hooks(panel.render_hooks());
    panel.register(&runtime).unwrap();

    let mounted = runtime
        .mount("/admin/inspect", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = mounted.html.clone();

    assert!(
        html.contains("RUNTIME_OK:admin:PanelSide:/admin/inspect:false"),
        "{html}"
    );
    assert!(
        html.contains("T_PAGE_START") && html.contains("T_PAGE_END"),
        "{html}"
    );

    let markers = [
        "T_END_START",
        "T_SEARCH_BEFORE",
        "kxed-global-search",
        "T_SEARCH_AFTER",
        "T_TENANT_BEFORE",
        "kxed-tenant-switcher",
        "T_TENANT_AFTER",
        "T_USER_BEFORE",
        "kxed-user-menu",
        "T_USER_AFTER",
        "kxed-theme-switch",
        "T_END_TRUE",
        "</main>",
        "<footer class=\"kxed-page-footer\">",
        "T_PANEL_FOOTER",
        "</footer>",
    ];
    let mut prev = 0;
    for marker in markers {
        let pos = html
            .find(marker)
            .unwrap_or_else(|| panic!("missing `{marker}` in:\n{html}"));
        assert!(pos >= prev, "`{marker}` at {pos} < {prev} in:\n{html}");
        prev = pos;
    }

    let doc_html = doc_layout.document("Inspect", &mounted).to_html().unwrap();
    assert!(
        doc_html.contains("<meta name=\"x-panel-hook\" content=\"ok\">"),
        "{doc_html}"
    );

    // ResourcePage 标记 has_inner_page = true，由内层 ResourcePage 独占触发 PageStart/PageEnd，外层 PageLayout 不会重复触发。
    let resource_page = runtime
        .mount("/admin/notes", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let resource_html = resource_page.html;
    assert_eq!(
        resource_html.matches("T_PAGE_START").count(),
        1,
        "ResourcePage should own PageStart once while outer PageLayout skips it: {resource_html}"
    );
    assert_eq!(
        resource_html.matches("T_PAGE_END").count(),
        1,
        "ResourcePage should own PageEnd once while outer PageLayout skips it: {resource_html}"
    );

    // 404 兜底页应触发带 StatusError 作用域的 ErrorPageBefore/ErrorPageAfter。
    let missing = runtime
        .mount(
            "/admin/does-not-exist",
            None,
            Viewer::authenticated("alice"),
        )
        .await
        .unwrap();
    let missing_html = missing.html;
    let err_before = missing_html.find("T_ERROR_BEFORE").expect("error before");
    let err_after = missing_html.find("T_ERROR_AFTER").expect("error after");
    assert!(err_before < err_after, "{missing_html}");
}

#[tokio::test]
async fn panel_frame_render_and_render_app_page_inject_render_hook_runtime() {
    let runtime = LivecellRuntime::default();
    let (res, shells) = collect_shells(|| {
        Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
            .page("work", "Work", || Counter {
                calls: Arc::default(),
                drops: Arc::default(),
            })
            .with_render_hook_registration(
                RenderHookRegistration::new(ShellHook::Footer, |ctx, sink| {
                    sink.buf
                        .push_escaped(&format!("FRAME_FOOTER:{:?}", ctx.ambient().layout));
                })
                .scope(HookScope::panel("admin")),
            )
            .with_render_hook(ShellHook::TopbarEnd, |_, sink| {
                sink.buf.push_static("FRAME_TOPBAR_END");
            })
            .with_render_hook(PageHook::ContentBefore, |_, sink| {
                sink.buf.push_static("FRAME_CONTENT_BEFORE");
            })
            .register(&runtime)
    });
    res.unwrap();
    let shell = shells.into_iter().next().expect("panel shell handle");
    assert!(!shell.render_hooks().is_empty());

    let frame = (shell.framer)(FrameVisit {
        viewer: Viewer::authenticated("alice"),
        active_path: Some("/admin/work".into()),
        params: BTreeMap::new(),
        language: Language::default(),
        return_to: "/admin/work?page=2".into(),
    })
    .await
    .unwrap()
    .expect("allowed frame");

    let static_panel_html = frame
        .render(&Language::default(), "Import", "STATIC_BODY")
        .into_string();
    assert!(
        static_panel_html.contains("FRAME_TOPBAR_END"),
        "{static_panel_html}"
    );
    assert!(
        static_panel_html.contains("FRAME_CONTENT_BEFORE"),
        "{static_panel_html}"
    );
    assert!(
        static_panel_html.contains(&format!("FRAME_FOOTER:{:?}", HookLayoutKind::PanelSide)),
        "{static_panel_html}"
    );
    assert!(
        static_panel_html.find("</main>").unwrap()
            < static_panel_html
                .find("<footer class=\"kxed-page-footer\">")
                .unwrap(),
        "{static_panel_html}"
    );

    let app_page_html = frame
        .render_app_page(
            &Language::default(),
            Some("Account"),
            None,
            Some(("Back", "/admin")),
            None,
            "ACCOUNT_BODY",
        )
        .into_string();
    assert!(
        app_page_html.contains("FRAME_TOPBAR_END"),
        "{app_page_html}"
    );
    assert!(
        app_page_html.contains("FRAME_CONTENT_BEFORE"),
        "{app_page_html}"
    );
    assert!(
        app_page_html.contains(&format!("FRAME_FOOTER:{:?}", HookLayoutKind::App)),
        "{app_page_html}"
    );
    assert!(
        app_page_html.find("</main>").unwrap()
            < app_page_html
                .find("<footer class=\"kxed-page-footer\">")
                .unwrap(),
        "{app_page_html}"
    );
}
