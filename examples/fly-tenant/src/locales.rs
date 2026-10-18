//! 示例自带的 `config/livecell.toml` 与 main 同样经 `LivecellPlugin::with_messages` 装进 runtime 的目录：
//! 清单里的每种语言都有文案。示例自己的订单文案在 en 与 zh-CN 两份 FTL 里键集一致，协商出中文时界面不混入英文。

use crate::i18n::{EN_FTL, MESSAGES, ZH_CN_FTL};
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::sdui::i18n::message_keys;
use kxed::plugins::livecell::{Language, LivecellConfig, LivecellPlugin, Locale};
use kxed::testing::PluginHarness;

#[test]
fn the_shipped_language_list_is_covered_by_the_catalog_main_installs() {
    let section = ConfigLoader::testing()
        .root(env!("CARGO_MANIFEST_DIR"))
        .read_files(true)
        .load()
        .unwrap()
        .config::<LivecellConfig>()
        .unwrap();
    let (default, supported) = section.i18n().locales().unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(supported, [Locale::en(), zh.clone()]);
    let own: Vec<Locale> = MESSAGES
        .sources()
        .iter()
        .map(|(tag, _)| Locale::parse(tag).unwrap())
        .collect();
    assert_eq!(own, supported);

    // 与 main 同一条接线：目录由 `with_messages` 组装，build 期按语言清单装进 runtime。
    let livecell = LivecellPlugin::new().with_messages(&MESSAGES).unwrap();
    let runtime = livecell.runtime();
    let tags: Vec<String> = supported.iter().map(ToString::to_string).collect();
    let harness = PluginHarness::new()
        .config_override("livecell.i18n.default_locale", default.to_string())
        .config_override("livecell.i18n.supported", tags)
        .plugin(livecell);
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut running = harness.boot().await.unwrap();
            let catalog = runtime.catalog().unwrap();
            assert_eq!(catalog.message(&zh, "fly-save"), "保存");
            assert_eq!(catalog.message(&zh, "order-brand"), "订单后台");
            running.shutdown().await.unwrap();
        });
}

#[test]
fn order_messages_exist_in_both_languages() {
    let english = message_keys(EN_FTL);
    assert!(english.len() > 15, "{}", english.len());
    assert_eq!(english, message_keys(ZH_CN_FTL));
    let bare = |tag: &str| Language::new(Locale::parse(tag).unwrap(), None);
    let zh = bare("zh-CN");
    for key in &english {
        assert_ne!(
            MESSAGES.text(&zh, key),
            MESSAGES.text(&Language::default(), key),
            "{key}"
        );
    }
    assert_eq!(MESSAGES.text(&zh, "order-label"), "订单");
    assert_eq!(MESSAGES.text(&bare("fr"), "order-label"), "Order");
}
