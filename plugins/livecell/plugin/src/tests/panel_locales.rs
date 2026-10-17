//! Fly 界面语言只由 `livecell.i18n.*` 声明：Panel 目录提供文案，默认语言与可协商集合取自配置。

use crate::{LivecellPlugin, LivecellRuntime};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{Locale, Viewer};
use kxed_livecell_fly::{Panel, PanelAccess};
use kxed_livecell_sdui::i18n::Builtin;
use serde_json::json;
use std::sync::Arc;

struct Everyone;

impl PanelAccess for Everyone {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

fn zh() -> Locale {
    Locale::parse("zh-CN").unwrap()
}

async fn boot(
    default_locale: &str,
    supported: &[&str],
) -> Result<(RunningPluginHarness, LivecellRuntime), String> {
    let catalog = Panel::new("admin", "/admin", Arc::new(Everyone))
        .catalog("zh-CN", "app-title = 订单")
        .build_catalog()
        .unwrap();
    let livecell = LivecellPlugin::new().with_catalog(catalog);
    let runtime = livecell.runtime();
    let running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .config_override("livecell.i18n.default_locale", json!(default_locale))
        .config_override("livecell.i18n.supported", json!(supported))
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
        .config_override("livecell.i18n.supported", json!(["en", "zh-CN"]))
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh(), "fly-save"), "保存");
    assert_eq!(
        catalog.message(&zh(), "app-title"),
        MESSAGES.text(&zh(), "app-title")
    );
    assert_eq!(catalog.message(&zh(), "sdui-search"), "查找");
    assert_eq!(catalog.message(&Locale::en(), "sdui-search"), "Search");
    running.shutdown().await.unwrap();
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
