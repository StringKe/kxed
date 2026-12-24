mod catalog;
mod check;
mod conformance;
mod direction;
mod export;
mod format;
mod negotiate;
mod overlay;
mod source_check;

use super::*;
use std::fs;

pub(super) fn locale(tag: &str) -> Locale {
    Locale::parse(tag).expect("fixed tag")
}

pub(super) const EN: &str = "hello = Hello
farewell = Bye
items = { $count ->
    [one] One item
   *[other] { $count } items
}
";

pub(super) fn sample() -> I18n {
    let catalog = Catalog::builder()
        .add_ftl("en", EN)
        .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好"))
        .expect("catalog")
        .build();
    I18n::new(catalog, Locale::en(), vec![Locale::en(), locale("zh-CN")]).expect("i18n")
}

#[test]
fn construction_rejects_an_unsupported_default_and_a_locale_without_catalog() {
    let catalog = || {
        Catalog::builder()
            .add_ftl("en", "hello = Hello")
            .expect("en")
            .build()
    };
    let fr = locale("fr");
    assert_eq!(
        I18n::new(catalog(), fr.clone(), vec![Locale::en()]).unwrap_err(),
        I18nError::DefaultUnsupported("fr".into())
    );
    assert_eq!(
        I18n::new(catalog(), Locale::en(), vec![Locale::en(), fr]).unwrap_err(),
        I18nError::MissingCatalog("fr".into())
    );
}

/// 预检与启动共用 `check_setup`：没有目录时只允许单一语言，第二种语言没有任何文案可换。
#[test]
fn an_empty_catalog_admits_exactly_one_locale() {
    let de = locale("de");
    assert_eq!(
        check_setup(&Catalog::empty(), &de, std::slice::from_ref(&de)),
        Ok(())
    );
    assert!(I18n::new(Catalog::empty(), de.clone(), vec![de.clone()]).is_ok());
    assert_eq!(
        check_setup(&Catalog::empty(), &de, &[de.clone(), Locale::en()]),
        Err(I18nError::MissingCatalog("de".into()))
    );
}

#[test]
fn admit_keeps_supported_locales_and_maps_the_rest_to_the_default() {
    let i18n = sample();
    assert_eq!(i18n.admit(locale("zh-CN")), locale("zh-CN"));
    assert_eq!(i18n.admit(locale("fr")), Locale::en());
    assert_eq!(i18n.default_locale(), &Locale::en());
    assert_eq!(i18n.supported(), [Locale::en(), locale("zh-CN")]);
}

#[test]
fn a_locale_directory_tree_loads_every_ftl_file_and_rejects_a_bad_directory_name() {
    let root = tempfile::tempdir().expect("tempdir");
    let zh = root.path().join("zh-CN");
    fs::create_dir_all(&zh).expect("zh-CN dir");
    fs::create_dir_all(root.path().join("en")).expect("en dir");
    fs::write(root.path().join("en/main.ftl"), "hello = Hello").expect("en");
    fs::write(zh.join("a.ftl"), "hello = 你好").expect("zh a");
    fs::write(zh.join("b.ftl"), "bye = 再见").expect("zh b");
    fs::write(zh.join("notes.txt"), "ignored").expect("notes");
    fs::write(root.path().join("README.txt"), "ignored").expect("readme");
    let catalog = load_dir(root.path()).expect("load").build();
    let chinese = locale("zh-CN");
    let both = vec![Locale::en(), chinese.clone()];
    assert_eq!(catalog.locales(), both);
    let i18n = I18n::new(catalog, Locale::en(), both).expect("i18n");
    assert_eq!(i18n.t(&chinese, "bye"), "再见");

    fs::create_dir_all(root.path().join("not a tag")).expect("bad dir");
    let bad_name = load_dir(root.path());
    assert!(matches!(bad_name, Err(I18nError::InvalidLocale(_))));
    let absent = load_dir(&root.path().join("absent"));
    assert!(matches!(absent, Err(I18nError::Io { .. })));
}

#[test]
fn the_locale_cookie_round_trips_through_set_cookie_and_cookie_headers() {
    let zh = locale("zh-CN");
    let written = locale_set_cookie(&zh, true);
    assert_eq!(
        written,
        "kxed_locale=zh-CN; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax; Secure"
    );
    assert!(!locale_set_cookie(&zh, false).contains("Secure"));
    let pair = written.split(';').next().expect("name=value");
    let header = format!("theme=dark; {pair}; kxed_locale=en");
    assert_eq!(
        cookie_locale(&header),
        Some("zh-CN"),
        "the first value wins"
    );
    assert_eq!(cookie_locale("theme=dark; xkxed_locale=en"), None);
    assert_eq!(cookie_locale(""), None);
}

/// fuzz `i18n_locale` 的回归样本：首位是数字的 4 字符 variant 曾放过任意字符，不查可协商集合就把 `Locale` 交给 `locale_set_cookie` 的调用方会写出额外的 cookie 属性。
#[test]
fn a_tag_with_characters_outside_bcp47_is_rejected() {
    for tag in [
        "zha-1;q=",
        "zha-1;Q=",
        "en-1;Do",
        "en-1 x=",
        "en-1\"<>",
        "en-1é",
        "zh_CN",
        "en-US-abcd",
        "en--US",
        "en-",
    ] {
        assert!(
            matches!(Locale::parse(tag), Err(I18nError::InvalidLocale(_))),
            "{tag}"
        );
    }
    let supported = [locale("en"), locale("zh-CN")];
    let inputs = LocaleInputs {
        path: None,
        cookie: Some("zha-1;q="),
        viewer: Some("zh-CN"),
        accept_language: None,
    };
    assert_eq!(negotiate(inputs, &supported, &supported[0]), supported[1]);
}

/// fuzz `i18n_locale` 的回归样本：这类标签的规范写法再解析会改变大小写，必须整体拒绝。
#[test]
fn a_tag_whose_canonical_form_is_not_stable_is_rejected() {
    assert!(matches!(
        Locale::parse("zhx-private-Hant-TWaaaa"),
        Err(I18nError::InvalidLocale(_))
    ));
    for tag in ["en", "zh-CN", "zh-Hant-TW", "fr-CA", "EN-us"] {
        let parsed = locale(tag);
        assert_eq!(Locale::parse(parsed.as_str()).unwrap(), parsed, "{tag}");
    }
    assert_eq!(locale(" EN-us ").as_str(), "en-US");
    for tag in ["de-1996", "sl-IT-nedis", "ca-ES-valencia"] {
        assert_eq!(locale(tag).as_str(), tag);
    }
    let oversized = "a".repeat(MAX_LOCALE_BYTES + 1);
    assert!(matches!(
        Locale::parse(&oversized),
        Err(I18nError::InvalidLocale(shown)) if shown.len() == MAX_LOCALE_BYTES
    ));
}
