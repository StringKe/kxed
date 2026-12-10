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
        Color, Html, LiveComponent, LivecellRuntime, RenderCtx, RouteSkeleton, ThemeMode, Viewer,
    };
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[derive(Default)]
    struct Home;

    impl LiveComponent for Home {
        fn render(&self, _: RenderCtx<'_>) -> Html {
            Html::text("panel-home")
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
        .sidebar_footer(Html::text("v2.4.0-prod"))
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
    assert!(doc.contains("--kxed-primary:var(--kxed-indigo-8);"), "{doc}");
    assert!(doc.contains("--kxed-radius:var(--kxed-radius-lg, 0.875rem);"), "{doc}");
    assert!(doc.contains("--kxed-surface:#14161a;"), "{doc}");
    assert!(doc.contains("v2.4.0-prod"), "{doc}");
    assert!(!doc.contains("kxed-theme-switch"), "{doc}");
    assert!(doc.contains(r#"data-kxed-skeleton="dashboard""#), "{doc}");
}
