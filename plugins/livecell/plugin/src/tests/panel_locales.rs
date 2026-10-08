//! Fly 界面语言只由 `livecell.i18n.*` 声明：Panel 目录提供文案，默认语言与可协商集合取自配置。

use crate::{LivecellPlugin, LivecellRuntime};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{Locale, Viewer};
use kxed_livecell_fly::{Panel, PanelAccess, PanelFuture};
use serde_json::json;
use std::sync::Arc;

struct Everyone;

impl PanelAccess for Everyone {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async { Ok(true) })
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
    let livecell = LivecellPlugin::new().catalog(catalog);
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
