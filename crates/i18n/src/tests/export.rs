use super::*;
use std::collections::BTreeMap;
use std::sync::Arc;

#[test]
fn export_prefix_returns_only_static_messages_and_completes_from_fallback() {
    let catalog = Catalog::builder()
        .add_ftl(
            "en",
            r#"
-brand = Kxed
ui-save = Save
ui-cancel = Cancel
ui-brand = Welcome to { -brand }
ui-price = Price: $100
ui-greeting = Hello, { $name }!
ui-count = { $count ->
    [one] 1 item
   *[other] { $count } items
}
other-key = Not exported
"#,
        )
        .and_then(|b| {
            b.add_ftl(
                "zh-CN",
                r#"
-brand = Kxed
ui-save = 保存
ui-greeting = 你好，{ $name }！
"#,
            )
        })
        .expect("catalog")
        .build();
    let i18n = I18n::new(catalog, Locale::en(), vec![Locale::en(), locale("zh-CN")]).expect("i18n");

    let zh_map = i18n.export_prefix(&locale("zh-CN"), "ui-");
    let expected = BTreeMap::from([
        ("ui-brand".to_owned(), "Welcome to Kxed".to_owned()),
        ("ui-cancel".to_owned(), "Cancel".to_owned()),
        ("ui-price".to_owned(), "Price: $100".to_owned()),
        ("ui-save".to_owned(), "保存".to_owned()),
    ]);
    assert_eq!(zh_map, expected);

    // 导出过程跳过动态条目时不能污染 format_error_total 或 miss_total。
    assert!(i18n.catalog().format_error_total().is_empty());
    assert!(i18n.catalog().miss_total().is_empty());

    // `export_prefix_for` 支持显式标签与非法标签安全回退默认语种。
    assert_eq!(i18n.export_prefix_for("zh-CN", "ui-"), expected);
    assert_eq!(
        i18n.export_prefix_for("invalid_tag", "ui-").get("ui-save"),
        Some(&"Save".to_owned())
    );
}

#[test]
fn export_prefix_does_not_fall_back_when_target_locale_redefines_key_as_dynamic() {
    let catalog = Catalog::builder()
        .add_ftl("en", "ui-banner = Static banner\nui-ok = OK\n")
        .and_then(|b| b.add_ftl("zh-CN", "ui-banner = 你好 { $user }\nui-ok = 确定\n"))
        .expect("catalog")
        .build();
    let i18n = I18n::new(catalog, Locale::en(), vec![Locale::en(), locale("zh-CN")]).expect("i18n");

    let zh_map = i18n.export_prefix(&locale("zh-CN"), "ui-");
    assert_eq!(
        zh_map,
        BTreeMap::from([("ui-ok".to_owned(), "确定".to_owned())])
    );
}

#[test]
fn export_prefix_respects_overlay_and_replace_from() {
    let base = Catalog::builder()
        .add_ftl("en", "js-ok = OK\njs-cancel = Cancel\n")
        .and_then(|b| b.add_ftl("zh-CN", "js-ok = 确定\n"))
        .expect("base")
        .build();
    let i18n = I18n::new(base, Locale::en(), vec![Locale::en(), locale("zh-CN")]).expect("i18n");

    let overlay = Arc::new(
        OverlayCatalog::from_entries(
            i18n.shared_catalog(),
            [
                ("zh-CN", "js-ok", "好的"),
                ("zh-CN", "js-dynamic", "你好 { $name }"),
                ("zh-CN", "js-added", "新增"),
            ],
        )
        .expect("overlay"),
    );
    i18n.set_overlay(overlay);

    let exported = i18n.export_prefix(&locale("zh-CN"), "js-");
    assert_eq!(
        exported,
        BTreeMap::from([
            ("js-added".to_owned(), "新增".to_owned()),
            ("js-cancel".to_owned(), "Cancel".to_owned()),
            ("js-ok".to_owned(), "好的".to_owned()),
        ])
    );

    // 清除覆盖层后，使用 replace_from 热替换静态目录立即生效。
    i18n.clear_overlay();
    let reloaded = Catalog::builder()
        .add_ftl("en", "js-ok = Confirm\njs-cancel = Back\n")
        .and_then(|b| b.add_ftl("zh-CN", "js-ok = 确认\n"))
        .expect("reloaded")
        .build();
    i18n.catalog().replace_from(reloaded);
    assert_eq!(
        i18n.export_prefix(&locale("zh-CN"), "js-"),
        BTreeMap::from([
            ("js-cancel".to_owned(), "Back".to_owned()),
            ("js-ok".to_owned(), "确认".to_owned()),
        ])
    );
}
