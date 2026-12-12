//! Fly 界面语言只由 `i18n.default_locale` 与 `i18n.supported` 声明：`with_messages` 交入的目录提供文案，默认语言与可协商集合取自配置。

use crate::livecell::{LivecellPlugin, LivecellRuntime};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::sdui::i18n::Builtin;
use kxed_livecell::Locale;
use serde_json::json;
use std::sync::LazyLock;

fn zh() -> Locale {
    Locale::parse("zh-CN").unwrap()
}

async fn boot(
    default_locale: &str,
    supported: &[&str],
) -> Result<(RunningPluginHarness, LivecellRuntime), String> {
    static MESSAGES: LazyLock<Builtin> =
        LazyLock::new(|| Builtin::new(&[("zh-CN", "app-title = 订单")]).unwrap());
    let livecell = LivecellPlugin::new().with_messages(&MESSAGES).unwrap();
    let runtime = livecell.runtime();
    let running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("i18n.default_locale", json!(default_locale))
        .config_override("i18n.supported", json!(supported))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .map_err(|error| error.to_string())?;
    Ok((running, runtime))
}

#[tokio::test]
async fn the_configured_default_and_set_select_from_the_panel_catalog() {
    let (mut running, runtime) = boot("zh-CN", &["en", "zh-CN"]).await.unwrap();
    assert_eq!(runtime.default_locale(), zh());
    assert_eq!(runtime.supported_locales(), [Locale::en(), zh()]);
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh(), "fly-save"), "保存");
    assert_eq!(catalog.message(&zh(), "app-title"), "订单");
    running.shutdown().await.unwrap();

    // 目录里有 zh-CN 而配置没列：不可协商，页面停在配置的默认语言。
    let (mut running, runtime) = boot("en", &["en"]).await.unwrap();
    assert_eq!(runtime.default_locale(), Locale::en());
    assert_eq!(runtime.supported_locales(), [Locale::en()]);
    running.shutdown().await.unwrap();
}

/// 应用只交一份 `Builtin`：runtime 目录同时带内置文案与应用文案，render 里的 `ctx.t` 与 render 外取到同一份；
/// 应用写的同名内置 key 替换内置文案，不报重复定义。
#[tokio::test]
async fn the_application_messages_reach_the_runtime_through_one_call() {
    static MESSAGES: std::sync::LazyLock<Builtin> = std::sync::LazyLock::new(|| {
        Builtin::new(&[
            ("en", "app-title = Orders"),
            ("zh-CN", "app-title = 订单\nsdui-search = 查找"),
        ])
        .unwrap()
    });
    let livecell = LivecellPlugin::new().with_messages(&MESSAGES).unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("i18n.supported", json!(["en", "zh-CN"]))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh(), "fly-save"), "保存");
    assert_eq!(
        catalog.message(&zh(), "app-title"),
        MESSAGES.text(&runtime.language(zh()), "app-title")
    );
    assert_eq!(catalog.message(&zh(), "sdui-search"), "查找");
    assert_eq!(catalog.message(&Locale::en(), "sdui-search"), "Search");
    running.shutdown().await.unwrap();
}

/// Panel 的自定义页与 Resource、仪表盘同一种导航条目：名字按首屏协商出的语言取，图标照常画出。
#[cfg(feature = "livecell-fly")]
mod panel_page_labels {
    use super::{json, Builtin, LazyLock, LivecellPlugin, PluginHarness, Router};
    use axum::body::Body;
    use axum::http::{header, Request};
    use kxed_livecell::fly::{Label, Panel, PanelAccess};
    use kxed_livecell::{LiveComponent, PreEscaped, RenderCtx, RenderSink, Viewer};
    use std::sync::Arc;
    use tower::ServiceExt;

    static MESSAGES: LazyLock<Builtin> = LazyLock::new(|| {
        Builtin::new(&[
            ("en", "app-reports = Reports"),
            ("zh-CN", "app-reports = 报表"),
        ])
        .unwrap()
    });

    struct Open;

    impl PanelAccess for Open {
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
            Ok(true)
        }
    }

    struct Report;

    impl LiveComponent for Report {
        fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("report body");
        }
    }

    #[tokio::test]
    async fn a_panel_page_label_follows_the_accept_language_of_the_first_screen() {
        let livecell = LivecellPlugin::new().with_messages(&MESSAGES).unwrap();
        let reports = Label::new(|page| MESSAGES.text(page, "app-reports"))
            .icon(PreEscaped("reports-icon"));
        Panel::new("admin", "/admin", Arc::new(Open))
            .page("reports", reports, || Report)
            .page("plain", "Plain", || Report)
            .register(&livecell.runtime())
            .unwrap();
        let mut running = PluginHarness::new()
            .config_override("livecell.forward.enabled", json!("false"))
            .config_override("i18n.supported", json!(["en", "zh-CN"]))
            .plugin(livecell)
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        for (language, label) in [("zh-CN", ">报表<"), ("en", ">Reports<")] {
            let request = Request::get("/admin/plain")
                .header(header::ACCEPT_LANGUAGE, language)
                .body(Body::empty())
                .unwrap();
            let response = running.http().unwrap().oneshot(request).await.unwrap();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            assert!(body.contains(label), "{language}: {body}");
            assert!(body.contains(">reports-icon<"), "{language}: {body}");
        }
        running.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_configured_locale_without_panel_texts_fails_the_boot() {
    let error = boot("en", &["en", "fr"])
        .await
        .err()
        .expect("fr has no catalog");
    assert!(
        error.contains("supported locale fr has no catalog"),
        "{error}"
    );
}
