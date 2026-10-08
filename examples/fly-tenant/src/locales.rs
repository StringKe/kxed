//! 示例自带的 `config/livecell.toml` 与 Panel 目录一起装进 runtime：清单里的每种语言都有文案。

use kxed::plugins::livecell::fly::{Panel, PanelAccess, PanelFuture};
use kxed::plugins::livecell::{LivecellRuntime, LivecellSection, Locale, Viewer};
use kxed::ConfigLoader;
use std::sync::Arc;

struct Nobody;

impl PanelAccess for Nobody {
    fn allows<'a>(&'a self, _: &'a str, _: &'a Viewer, _: &'a str) -> PanelFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }
}

#[test]
fn the_shipped_language_list_is_covered_by_the_panel_catalog() {
    let section = ConfigLoader::testing()
        .root(env!("CARGO_MANIFEST_DIR"))
        .read_files(true)
        .load()
        .unwrap()
        .section::<LivecellSection>()
        .unwrap();
    let (default, supported) = section.i18n().locales().unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(supported, [Locale::en(), zh.clone()]);

    let catalog = Panel::new("admin", "/t/{tenant}", Arc::new(Nobody))
        .build_catalog()
        .unwrap();
    let runtime = LivecellRuntime::default();
    runtime.i18n(catalog, default, supported).unwrap();
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh, "fly-save"), "保存");
}
