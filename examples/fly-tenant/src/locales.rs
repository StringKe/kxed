//! 示例自带的 `config/livecell.toml` 与 main 经 `with_messages` 交给 `LivecellPlugin` 的目录一起装进 runtime：
//! 清单里的每种语言都有文案。示例自己的订单文案在 en 与 zh-CN 两份 FTL 里键集一致，协商出中文时界面不混入英文。

use crate::i18n::{EN_FTL, MESSAGES, ZH_CN_FTL};
use kxed::config::ConfigLoader;
use kxed::plugins::livecell::fly;
use kxed::plugins::livecell::sdui::i18n::message_keys;
use kxed::plugins::livecell::{LivecellConfig, LivecellRuntime, Locale};

#[test]
fn the_shipped_language_list_is_covered_by_the_fly_catalog() {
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

    let runtime = LivecellRuntime::default();
    runtime
        .i18n(
            fly::i18n::catalog()
                .unwrap()
                .add_sources(&MESSAGES.sources())
                .unwrap()
                .build(),
            default,
            supported,
        )
        .unwrap();
    let catalog = runtime.catalog().unwrap();
    assert_eq!(catalog.message(&zh, "fly-save"), "保存");
    assert_eq!(catalog.message(&zh, "order-brand"), "订单后台");
}

#[test]
fn order_messages_exist_in_both_languages() {
    let english = message_keys(EN_FTL);
    assert!(english.len() > 20, "{}", english.len());
    assert_eq!(english, message_keys(ZH_CN_FTL));
    let zh = Locale::parse("zh-CN").unwrap();
    for key in &english {
        assert_ne!(
            MESSAGES.text(&zh, key),
            MESSAGES.text(&Locale::en(), key),
            "{key}"
        );
    }
    assert_eq!(MESSAGES.text(&zh, "order-label"), "订单");
    assert_eq!(
        MESSAGES.text(&Locale::parse("fr").unwrap(), "order-label"),
        "Order"
    );
}
