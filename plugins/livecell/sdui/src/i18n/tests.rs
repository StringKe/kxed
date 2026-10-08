use super::*;

/// 只装一种语言的目录：查不到的 key 没有英文可回退，必然计入 `missing_total`。
fn assert_covers(locale: &str, source: &str, keys: &[String]) {
    let catalog = Catalog::builder()
        .add_ftl(locale, source)
        .expect("built-in catalog parses")
        .build();
    let tag = Locale::parse(locale).unwrap();
    let missing: Vec<&String> = keys
        .iter()
        .filter(|key| catalog.message(&tag, key) == **key)
        .collect();
    assert!(missing.is_empty(), "{locale} lacks {missing:?}");
    assert!(
        catalog.missing_total().is_empty(),
        "{locale}: {:?}",
        catalog.missing_total()
    );
}

#[test]
fn every_english_message_has_a_simplified_chinese_translation() {
    let english = message_keys(EN_FTL);
    assert!(english.len() > 100, "{}", english.len());
    assert_covers("zh-CN", ZH_CN_FTL, &english);
    assert_covers("en", EN_FTL, &message_keys(ZH_CN_FTL));
}

#[test]
fn builtin_messages_follow_the_page_locale_and_fall_back_to_english() {
    let zh = Locale::parse("zh-CN").unwrap();
    let fr = Locale::parse("fr").unwrap();
    let page = RenderContext::new("p", 0).with_locale(&zh, None);
    assert_eq!(builtin().resolve(&page, "sdui-loading", &[]), "加载中");
    let direct = RenderContext::new("p", 0);
    assert_eq!(builtin().resolve(&direct, "sdui-loading", &[]), "Loading");
    let french = Catalog::builder()
        .add_ftl("fr", "sdui-loading = Chargement")
        .unwrap()
        .build();
    let page = RenderContext::new("p", 0).with_locale(&fr, Some(&french));
    assert_eq!(builtin().resolve(&page, "sdui-loading", &[]), "Chargement");
    assert_eq!(builtin().resolve(&page, "sdui-search", &[]), "Search");
    let total = builtin().resolve(
        &direct,
        "sdui-pagination-total",
        &[
            ("start", 11.0.into()),
            ("end", 20.0.into()),
            ("total", 95.0.into()),
        ],
    );
    assert_eq!(total, "11-20 of 95");
}

#[test]
fn application_keys_resolve_against_the_page_catalog_only() {
    let en = Locale::en();
    let app = Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .build();
    let page = RenderContext::new("p", 0).with_locale(&en, Some(&app));
    assert_eq!(builtin().resolve(&page, "greeting", &[]), "Hello");
    assert_eq!(builtin().resolve(&page, "sdui-loading", &[]), "Loading");
    assert!(app.missing_total().is_empty());
}

#[test]
fn record_errors_with_a_builtin_message_render_in_the_page_locale() {
    use crate::table::RecordError;
    let zh = Locale::parse("zh-CN").unwrap();
    let error = RecordError::denied("Loading")
        .with_builtin_message(BuiltinMessage::new(builtin(), "sdui-loading"));
    let page =
        crate::ClosureCtx::empty().localized(RenderContext::new("p", 0).with_locale(&zh, None));
    assert_eq!(error.localized_message(&page), "加载中");
    assert_eq!(error.message(), "Loading");
    assert!(error.builtin_message().unwrap().defined_by(builtin()));
    let plain = RecordError::denied("No access to orders");
    assert_eq!(plain.localized_message(&page), "No access to orders");
    assert_ne!(plain, error);
}

#[test]
fn the_seeded_builder_accepts_application_messages() {
    let catalog = catalog()
        .unwrap()
        .add_ftl("zh-CN", "app-title = 订单")
        .unwrap()
        .build();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(catalog.message(&zh, "app-title"), "订单");
    assert_eq!(catalog.message(&zh, "sdui-search"), "搜索");
}
