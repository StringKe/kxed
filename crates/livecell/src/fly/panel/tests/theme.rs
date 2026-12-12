use crate::fly::ADMIN_STYLE;
use crate::sdui::Assets;

#[test]
fn the_admin_theme_sets_the_gauge_and_semi_circle_variables_sdui_reads() {
    let assets = Assets::default().styles([ADMIN_STYLE]);
    let css = assets.file("admin.css").expect("admin theme");
    for variable in [
        "--kxed-gauge-rail",
        "--kxed-gauge-ink",
        "--kxed-gauge-axis",
        "--kxed-gauge-linecap",
        "--kxed-semi-circle-rail",
        "--kxed-semi-circle-label",
        "--kxed-semi-circle-linecap",
    ] {
        assert!(css.contains(&format!("{variable}:")), "{variable}");
    }
}

#[tokio::test]
async fn panel_theme_sidebar_footer_without_theme_switch_and_page_with_skeleton() {
    use super::{Access, Panel};
    use crate::fly::{DocumentLayout, PanelShellLayout, PanelTheme, Radius};
    use crate::sdui::{
        Color, LiveComponent, LivecellRuntime, RenderCtx, RenderSink, RouteSkeleton, SchemaNode,
        ThemeMode, Viewer,
    };
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[derive(Default)]
    struct Home;

    impl LiveComponent for Home {
        fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("panel-home");
        }
    }

    let theme = PanelTheme::new()
        .primary(Color::Indigo)
        .radius(Radius::Lg)
        .default_mode(ThemeMode::Dark)
        .token("--kxed-surface", "#14161a");

    let runtime = LivecellRuntime::default();
    let panel = Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .layout(PanelShellLayout::side())
        .theme(theme.clone())
        .sidebar_footer(SchemaNode::view("v2.4.0-prod"))
        .without_theme_switch()
        // 无前序条目时安全忽略且不 panic
        .skeleton(RouteSkeleton::Detail)
        .page_with_skeleton("/home", "Home", RouteSkeleton::Dashboard, Home::default);

    assert_eq!(panel.current_theme(), Some(&theme));
    panel.register(&runtime).expect("register panel");

    let mounted = runtime
        .mount("/admin/home", None, Viewer::authenticated("alice"))
        .await
        .expect("mount panel home");

    let doc = DocumentLayout::new()
        .theme(theme)
        .document(mounted.chrome.title_or("/admin/home"), &mounted)
        .to_html()
        .expect("render doc");

    assert!(doc.contains(r#"data-kxed-theme="dark""#), "{doc}");
    assert!(
        doc.contains("--kxed-primary:var(--kxed-indigo-8);"),
        "{doc}"
    );
    assert!(
        doc.contains("--kxed-radius:var(--kxed-radius-md);"),
        "{doc}"
    );
    assert!(doc.contains("--kxed-surface:#14161a;"), "{doc}");
    assert!(doc.contains("v2.4.0-prod"), "{doc}");
    assert!(!doc.contains("kxed-theme-switch"), "{doc}");
    assert!(doc.contains(r#"data-kxed-skeleton="dashboard""#), "{doc}");
}

#[tokio::test]
async fn app_layout_theme_switch_localizes_zh_and_account_tokens_url_fallback_works() {
    use super::Panel;
    use crate::fly::panel::{collect_shells, AccountLinks, FrameVisit, PanelAccess};
    use crate::sdui::{
        Language, LiveComponent, LivecellRuntime, Locale, RenderCtx, RenderSink, Viewer,
    };
    use std::collections::BTreeMap;
    use std::sync::Arc;

    struct AccountAccess;

    impl PanelAccess for AccountAccess {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }

        fn account_links(&self) -> Option<AccountLinks> {
            Some(AccountLinks {
                profile: "/account/profile".to_owned(),
                sessions: "/account/sessions".to_owned(),
                logout: "/account/logout".to_owned(),
                tenant: "/account/tenant".to_owned(),
                stop_impersonating: "/account/stop-impersonating".to_owned(),
            })
        }

        fn account_tokens_url(&self) -> Option<String> {
            Some("/account/tokens".to_owned())
        }
    }

    #[derive(Default)]
    struct Home;

    impl LiveComponent for Home {
        fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("home");
        }
    }

    let runtime = LivecellRuntime::default();
    let (res, shells) = collect_shells(|| {
        Panel::new("admin", "/admin", Arc::new(AccountAccess))
            .page("/home", "Home", Home::default)
            .register(&runtime)
    });
    res.expect("register panel");
    let shell = shells.into_iter().next().expect("collected shell");

    for tag in ["zh", "zh-CN"] {
        let lang = Language::new(Locale::parse(tag).unwrap(), None);
        let frame = (shell.framer)(FrameVisit {
            viewer: Viewer::authenticated("alice"),
            active_path: None,
            params: BTreeMap::new(),
            language: lang.clone(),
            return_to: "/admin/home".to_owned(),
        })
        .await
        .expect("framer ok")
        .expect("framer allowed");

        let html = frame
            .render_app_page(
                &lang,
                Some("个人中心"),
                None,
                Some(("返回后台", "/admin/home")),
                None,
                "profile-body",
            )
            .into_string();

        assert!(html.contains(">浅色<"), "{tag}: {html}");
        assert!(html.contains(">深色<"), "{tag}: {html}");
        assert!(html.contains(">跟随系统<"), "{tag}: {html}");
        assert!(!html.contains(">Light<"), "{tag}: {html}");
        assert!(!html.contains(">Dark<"), "{tag}: {html}");
        assert!(!html.contains(">Auto<"), "{tag}: {html}");
        assert!(
            html.contains("/account/tokens?return_to=%2Fadmin%2Fhome"),
            "{tag}: {html}"
        );
    }
}
