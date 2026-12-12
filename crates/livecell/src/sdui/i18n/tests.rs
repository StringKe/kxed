use super::*;
use crate::sdui::RenderCtx;

/// 只装一种语言的目录：查不到的 key 没有英文可回退，必然计入 `miss_total`。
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
        catalog.miss_total().is_empty(),
        "{locale}: {:?}",
        catalog.miss_total()
    );
}

#[test]
fn every_english_message_has_a_simplified_chinese_translation() {
    let english = message_keys(EN_FTL);
    assert!(english.len() > 100, "{}", english.len());
    assert_covers("zh-CN", ZH_CN_FTL, &english);
    assert_covers("hi", HI_FTL, &english);
    assert_covers("en", EN_FTL, &message_keys(ZH_CN_FTL));
    assert_covers("en", EN_FTL, &message_keys(HI_FTL));
}

#[test]
fn newly_localized_sdui_components_resolve_across_en_zh_and_hi() {
    use crate::sdui::fields::MoneyInput;
    use crate::sdui::{ChartKind, ClosureCtx, RenderOperation, Validator, Viewer};
    use serde_json::json;

    for (tag, expected_chart, expected_invalid, expected_min) in [
        ("en", "Sankey chart", "Enter a valid amount", "10.00"),
        (
            "zh-CN",
            "桑基图",
            "请输入合法的金额数字",
            "金额不能小于 10.00",
        ),
        ("hi", "सैंकी चार्ट", "मान्य राशि दर्ज करें", "10.00"),
    ] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("p", 0).with_locale(&locale, None);
        let ctx = ClosureCtx::empty().with_page_language(page);
        assert_eq!(ChartKind::Sankey.label(&ctx), expected_chart);

        let field = MoneyInput::make("amount").min("10.00").max("99.99");
        let validator = Validator::new().field(&field);
        let bad = validator.run_localized(
            &json!({"amount": "abc"}),
            &Viewer::anonymous(),
            RenderOperation::Event,
            &page,
        );
        assert_eq!(
            bad.get("amount")
                .and_then(|v| v.first())
                .map(String::as_str),
            Some(expected_invalid),
            "{tag}"
        );
        let low = validator.run_localized(
            &json!({"amount": "5.00"}),
            &Viewer::anonymous(),
            RenderOperation::Event,
            &page,
        );
        assert!(
            low.get("amount")
                .and_then(|v| v.first())
                .is_some_and(|msg| msg.contains(expected_min)),
            "{tag}: {:?}",
            low.get("amount")
        );
    }
}

/// 校验文案显示在输入框下，按单句省略句号；中文里字段称呼直接接在文字前后。
#[test]
fn validation_messages_are_bare_sentences_in_both_languages() {
    let zh = Locale::parse("zh-CN").unwrap();
    let rules: Vec<String> = message_keys(EN_FTL)
        .into_iter()
        .filter(|key| key.starts_with("sdui-rule-"))
        .collect();
    assert!(rules.len() > 40, "{}", rules.len());
    for key in &rules {
        let english = builtin().catalog().message(&Locale::en(), key);
        assert!(!english.ends_with('.'), "{key}: {english}");
        let chinese = builtin().catalog().message(&zh, key);
        assert!(!chinese.ends_with('。'), "{key}: {chinese}");
        assert!(!chinese.contains(":attribute "), "{key}: {chinese}");
        assert!(!chinese.contains(" :attribute"), "{key}: {chinese}");
    }
}

/// 缺省确认标题写成「动词 + 这个 + 对象？」，缺省占位说明状态而不是催促用户。
#[test]
fn default_confirmation_headings_and_select_placeholder_state_the_situation() {
    let zh = Locale::parse("zh-CN").unwrap();
    let message = |locale: &Locale, key: &str| builtin().catalog().message(locale, key);
    for key in [
        "sdui-action-delete-heading",
        "sdui-action-replicate-heading",
        "sdui-modal-heading",
        "sdui-popconfirm-title",
    ] {
        let chinese = message(&zh, key);
        assert!(
            chinese.ends_with('？') && chinese.contains('这'),
            "{key}: {chinese}"
        );
        assert!(message(&Locale::en(), key).ends_with('?'), "{key}");
    }
    assert_eq!(message(&zh, "sdui-select-placeholder"), "未选择");
    assert_eq!(message(&zh, "sdui-select"), "选择");
    assert_eq!(
        message(&Locale::en(), "sdui-select-placeholder"),
        "Not selected"
    );
}

#[test]
fn builtin_messages_follow_the_page_locale_and_fall_back_to_english() {
    let zh = Locale::parse("zh-CN").unwrap();
    let fr = Locale::parse("fr").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    assert_eq!(builtin().text(&page, "sdui-loading"), "加载中");
    let bare = Language::from(zh.clone());
    assert_eq!(builtin().text(&bare, "sdui-loading"), "加载中");
    let direct = RenderCtx::new("p", 0);
    assert_eq!(builtin().text(&direct, "sdui-loading"), "Loading");
    let french = Catalog::builder()
        .add_ftl("fr", "sdui-loading = Chargement")
        .unwrap()
        .build();
    let page = RenderCtx::new("p", 0).with_locale(&fr, Some(&french));
    assert_eq!(builtin().text(&page, "sdui-loading"), "Chargement");
    assert_eq!(builtin().text(&page, "sdui-search"), "Search");
    let total = builtin().text_with(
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
    let page = RenderCtx::new("p", 0).with_locale(&en, Some(&app));
    assert_eq!(builtin().text(&page, "greeting"), "Hello");
    assert_eq!(builtin().text(&page, "sdui-loading"), "Loading");
    assert!(app.miss_total().is_empty());
}

/// 与 `livecell-*` 同一查找顺序：应用为 en 写的 `sdui-*` 条目替换内置英文，中文页面与没写的项仍取内置文案。
#[test]
fn an_application_entry_overrides_the_built_in_text_in_its_own_locale() {
    let app = catalog_builder()
        .unwrap()
        .override_sources(&[(
            "en",
            "sdui-loading = Fetching\nsdui-notification-close = Dismiss",
        )])
        .unwrap()
        .build();
    let en = Locale::en();
    let zh = Locale::parse("zh-CN").unwrap();
    let english = RenderCtx::new("p", 0).with_locale(&en, Some(&app));
    assert_eq!(builtin().text(&english, "sdui-loading"), "Fetching");
    assert_eq!(builtin().text(&english, "sdui-search"), "Search");
    let chinese = RenderCtx::new("p", 0).with_locale(&zh, Some(&app));
    assert_eq!(builtin().text(&chinese, "sdui-loading"), "加载中");
    let record = crate::NotificationRecord {
        id: "n1".to_string(),
        level: "info".to_string(),
        message: "Saved".to_string(),
        read: false,
    };
    let notification = {
        let mut buf = crate::HtmlBuffer::new();
        let mut assets = crate::AssetCollector::new();
        let mut sink = crate::RenderSink::new(&mut buf, &mut assets);
        crate::sdui::NotificationTheme::new().render_localized(
            std::slice::from_ref(&record),
            &english,
            &mut sink,
        );
        buf.into_string()
    };
    assert!(
        notification.contains("aria-label=\"Dismiss\""),
        "{notification}"
    );
    assert!(app.miss_total().is_empty());
}

#[test]
fn record_errors_with_a_builtin_message_render_in_the_page_locale() {
    use crate::sdui::table::RecordError;
    let zh = Locale::parse("zh-CN").unwrap();
    let error = RecordError::forbidden("Loading")
        .with_builtin_message(BuiltinMessage::new(builtin(), "sdui-loading"));
    let page = crate::sdui::ClosureCtx::empty()
        .with_page_language(RenderCtx::new("p", 0).with_locale(&zh, None));
    assert_eq!(error.localized_message(&page), "加载中");
    assert_eq!(
        error.localized_message(&Language::from(zh.clone())),
        "加载中"
    );
    assert_eq!(error.message(), "Loading");
    assert!(error.builtin_message().unwrap().is_defined_by(builtin()));
    let plain = RecordError::forbidden("No access to orders");
    assert_eq!(plain.localized_message(&page), "No access to orders");
    assert_ne!(plain, error);
    let translated = RecordError::translated(BuiltinMessage::new(builtin(), "sdui-loading"));
    assert_eq!(translated.message(), "Loading");
    assert!(translated.is_retryable());
    assert_eq!(translated.localized_message(&page), "加载中");
}

/// 应用的一份 FTL 同时编译进 `Builtin` 与 runtime 目录：render 之外、闭包标签与 `ctx.t` 取到同一条文案。
#[test]
fn one_application_catalog_serves_render_closures_and_text_outside_render() {
    const APP: &[(&str, &str)] = &[
        ("en", "order-missing = Order not found"),
        ("zh-CN", "order-missing = 订单不存在"),
    ];
    static MESSAGES: std::sync::LazyLock<Builtin> =
        std::sync::LazyLock::new(|| Builtin::new(APP).unwrap());
    let zh = Locale::parse("zh-CN").unwrap();
    let bare = Language::from(zh.clone());
    assert_eq!(MESSAGES.text(&bare, "order-missing"), "订单不存在");
    assert_eq!(
        MESSAGES.message("order-missing").text(&Language::default()),
        "Order not found"
    );
    let runtime = catalog_builder().unwrap().add_sources(APP).unwrap().build();
    let page = RenderCtx::new("p", 0).with_locale(&zh, Some(&runtime));
    assert_eq!(page.t("order-missing"), "订单不存在");
    let ctx = crate::sdui::ClosureCtx::empty().with_page_language(page);
    assert_eq!(MESSAGES.label("order-missing").get(&ctx), "订单不存在");
    assert_eq!(ctx.t("sdui-search"), "搜索");
}

#[test]
fn the_seeded_builder_accepts_application_messages() {
    let catalog = catalog_builder()
        .unwrap()
        .add_ftl("zh-CN", "app-title = 订单")
        .unwrap()
        .build();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(catalog.message(&zh, "app-title"), "订单");
    assert_eq!(catalog.message(&zh, "sdui-search"), "搜索");
}
