use super::{locale, sample};
use crate::{
    validate_message_ftl, Catalog, CatalogLookup, I18nError, Locale, MessageArg, OverlayCatalog,
};
use std::sync::Arc;

const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

#[test]
fn overlay_catalog_overrides_entries_and_falls_back_to_base_catalog() {
    let base = Arc::new(
        Catalog::builder()
            .add_ftl("en", "hello = Hello\nbye = Goodbye\nonly-en = Only EN")
            .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好\nbye = 再见"))
            .and_then(|builder| builder.add_ftl("ar", "hello = مرحبا { $name }"))
            .expect("base")
            .build(),
    );
    let overlay = OverlayCatalog::from_entries(
        Arc::clone(&base),
        [
            ("zh-CN", "hello", "您好，{ $name }！"),
            ("en", "only-en", "Overridden EN"),
            ("ar", "hello", "أهلاً { $name }"),
        ],
    )
    .expect("overlay");

    let zh = locale("zh-CN");
    let en = Locale::en();
    let ar = locale("ar");
    let args = [("name", MessageArg::from("Ada"))];

    assert_eq!(overlay.len(), 3);
    assert!(!overlay.is_empty());
    assert_eq!(overlay.message_with(&zh, "hello", &args), "您好，Ada！");
    // 目标语言未覆盖的条目保留其静态文案，不被默认语言的覆盖层抢占。
    assert_eq!(overlay.message(&zh, "bye"), "再见");
    assert_eq!(overlay.message(&zh, "only-en"), "Overridden EN");
    assert_eq!(
        overlay.message_with(&ar, "hello", &args),
        format!("أهلاً {FSI}Ada{PDI}")
    );
    // 独立的 OverlayCatalog 未安装到 base 时，不改变静态 base 自身的行为。
    assert_eq!(base.message(&zh, "hello"), "你好");
    assert_eq!(base.message(&en, "only-en"), "Only EN");
    assert_eq!(overlay.get(&zh, "missing-key", &[]), None);
    assert_eq!(overlay.message(&zh, "missing-key"), "missing-key");
    assert_eq!(base.miss_total(), vec![(zh, 1)]);
}

#[test]
fn overlay_rejects_broken_ftl_syntax_and_multiline_injection() {
    let en = Locale::en();
    assert!(matches!(
        validate_message_ftl(&en, "greeting", "Hello { $name"),
        Err(I18nError::Syntax { .. })
    ));
    assert!(matches!(
        validate_message_ftl(&en, "bad key", "Hello"),
        Err(I18nError::Syntax { .. })
    ));
    assert!(matches!(
        validate_message_ftl(&en, "greeting", "   \n  "),
        Err(I18nError::Syntax { .. })
    ));
    // 多行复数与普通多行文本在缩进包装后属于合法单条 Fluent 消息。
    validate_message_ftl(
        &en,
        "items",
        "{ $count ->\n    [one] One item\n   *[other] { $count } items\n}",
    )
    .expect("multiline plural is valid");

    let base = Arc::new(Catalog::empty());
    assert!(matches!(
        OverlayCatalog::from_entries(base, [("en", "broken", "Hello {")]),
        Err(I18nError::Syntax { .. })
    ));
}

#[test]
fn i18n_hot_swaps_overlay_and_restores_static_catalog_on_clear() {
    let i18n = sample();
    let zh = locale("zh-CN");
    assert_eq!(i18n.t(&zh, "hello"), "你好");

    let overlay = Arc::new(
        OverlayCatalog::from_entries(i18n.shared_catalog(), [("zh-CN", "hello", "动态问候")])
            .expect("overlay"),
    );
    i18n.set_overlay(Arc::clone(&overlay));
    assert_eq!(i18n.t(&zh, "hello"), "动态问候");
    // 共享 Catalog 同步生效，RequestLanguage 与页面组件无需重建句柄。
    assert_eq!(i18n.catalog().message(&zh, "hello"), "动态问候");
    assert_eq!(i18n.t(&zh, "farewell"), "Bye");

    i18n.clear_overlay();
    assert_eq!(i18n.t(&zh, "hello"), "你好");
    assert_eq!(i18n.catalog().message(&zh, "hello"), "你好");

    let custom: Arc<dyn CatalogLookup> = overlay;
    i18n.set_lookup(custom);
    assert_eq!(i18n.t(&zh, "hello"), "动态问候");
}
