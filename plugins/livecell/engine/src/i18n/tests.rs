use super::*;

fn locale(tag: &str) -> Locale {
    Locale::parse(tag).unwrap()
}

fn catalog() -> Catalog {
    Catalog::builder()
        .add_ftl(
            "en",
            "greeting = Hello\nfarewell = Bye\nitems = { $count ->\n    [one] One item\n   *[other] { $count } items\n}\n",
        )
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build()
}

#[test]
fn negotiation_prefers_cookie_then_viewer_then_accept_language() {
    let supported = [locale("en"), locale("zh-CN"), locale("fr")];
    let default = locale("en");
    let all = LocaleInputs {
        cookie: Some("fr"),
        viewer: Some("zh-CN"),
        accept_language: Some("zh-CN,zh;q=0.9"),
    };
    assert_eq!(negotiate(all, &supported, &default), locale("fr"));
    let no_cookie = LocaleInputs {
        cookie: None,
        ..all
    };
    assert_eq!(negotiate(no_cookie, &supported, &default), locale("zh-CN"));
    let header_only = LocaleInputs {
        accept_language: Some("de;q=0.9, fr;q=0.8"),
        ..Default::default()
    };
    assert_eq!(negotiate(header_only, &supported, &default), locale("fr"));
    assert_eq!(
        negotiate(LocaleInputs::default(), &supported, &default),
        default
    );
}

/// fuzz `livecell_locale` 发现：这类标签的规范写法再解析会改变大小写，必须整体拒绝。
#[test]
fn a_tag_whose_canonical_form_is_not_stable_is_rejected() {
    assert!(matches!(
        Locale::parse("zhx-private-Hant-TWaaaa"),
        Err(I18nError::InvalidLocale(_))
    ));
    for tag in ["en", "zh-CN", "zh-Hant-TW", "fr-CA", "EN-us"] {
        let locale = locale(tag);
        assert_eq!(Locale::parse(locale.as_str()).unwrap(), locale, "{tag}");
    }
}

#[test]
fn malformed_or_unsupported_inputs_fall_through_to_the_next_source() {
    let supported = [locale("en"), locale("zh-CN")];
    let default = locale("en");
    let oversized = "a".repeat(MAX_LOCALE_BYTES + 1);
    for cookie in ["", "not a tag!", "de", oversized.as_str()] {
        let inputs = LocaleInputs {
            cookie: Some(cookie),
            viewer: None,
            accept_language: Some("zh-CN"),
        };
        assert_eq!(
            negotiate(inputs, &supported, &default),
            locale("zh-CN"),
            "{cookie}"
        );
    }
    let flood = format!("{},zh-CN", "x-y;q=0.1,".repeat(200));
    let inputs = LocaleInputs {
        accept_language: Some(&flood),
        ..Default::default()
    };
    assert_eq!(
        negotiate(inputs, &supported, &default),
        default,
        "an oversized header is ignored"
    );
}

#[test]
fn messages_fall_back_to_english_and_then_to_the_key() {
    let catalog = catalog();
    let zh = locale("zh-CN");
    assert_eq!(catalog.message(&zh, "greeting"), "你好");
    assert_eq!(catalog.message(&zh, "farewell"), "Bye");
    assert_eq!(
        catalog.missing_total(),
        Vec::new(),
        "a fallback to English is not a missing key"
    );
    assert_eq!(
        catalog.message_with(
            &locale("en"),
            "items",
            &[("count", MessageArg::from(3_i64))]
        ),
        "3 items"
    );
    assert_eq!(catalog.message(&zh, "nowhere"), "nowhere");
    assert_eq!(catalog.message(&zh, "nowhere.else"), "nowhere.else");
    assert_eq!(catalog.message(&locale("en"), "nowhere"), "nowhere");
    assert_eq!(catalog.missing_total(), vec![(locale("en"), 1), (zh, 2)]);
}

#[test]
fn a_catalog_with_a_syntax_error_or_a_duplicate_message_fails_closed() {
    let syntax = Catalog::builder().add_ftl("en", "greeting = Hello\n= broken");
    assert!(matches!(syntax, Err(I18nError::Syntax { .. })));
    let duplicate = Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("en", "greeting = Hi");
    assert!(matches!(duplicate, Err(I18nError::Duplicate { .. })));
    assert!(matches!(
        Catalog::builder().add_ftl("not a tag!", "greeting = Hi"),
        Err(I18nError::InvalidLocale(_))
    ));
}

#[test]
fn the_setup_rejects_locales_without_a_catalog() {
    let supported = vec![locale("en"), locale("fr")];
    assert_eq!(
        I18nSetup::new(catalog(), locale("en"), supported).err(),
        Some(I18nError::MissingCatalog("fr".to_string()))
    );
    assert_eq!(
        I18nSetup::new(catalog(), locale("fr"), vec![locale("en")]).err(),
        Some(I18nError::DefaultUnsupported("fr".to_string()))
    );
    assert!(I18nSetup::new(Catalog::empty(), locale("de"), vec![locale("de")]).is_ok());
    let setup =
        I18nSetup::new(catalog(), locale("en"), vec![locale("en"), locale("zh-CN")]).unwrap();
    assert_eq!(setup.admit(locale("fr")), locale("en"));
    assert_eq!(setup.admit(locale("zh-CN")), locale("zh-CN"));
}

#[test]
fn text_messages_resolve_in_the_render_locale() {
    let catalog = catalog();
    let zh = locale("zh-CN");
    let context = crate::RenderContext::new("p", 0).with_locale(&zh, Some(&catalog));
    assert_eq!(Text::msg("greeting").resolve(&context), "你好");
    assert_eq!(Text::from("literal").resolve(&context), "literal");
    assert_eq!(context.locale(), &zh);
    let bare = crate::RenderContext::new("p", 0);
    assert_eq!(bare.locale().as_str(), "en");
    assert_eq!(Text::msg("greeting").resolve(&bare), "greeting");
    assert_eq!(
        Text::msg("greeting").resolve_in(Some(&catalog), &zh),
        "你好"
    );
}
