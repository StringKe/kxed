//! 示例自带的 `config/livecell.toml` 与 main 交给 `LivecellPlugin` 的目录一起装进 runtime：清单里的每种语言都有文案。

use kxed::config::ConfigLoader;
use kxed::plugins::livecell::fly;
use kxed::plugins::livecell::{LivecellRuntime, LivecellSection, Locale};

#[test]
fn the_shipped_language_list_is_covered_by_the_fly_catalog() {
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

    let runtime = LivecellRuntime::default();
    runtime
        .i18n(fly::i18n::catalog().unwrap().build(), default, supported)
        .unwrap();
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh, "fly-save"), "保存");
}
