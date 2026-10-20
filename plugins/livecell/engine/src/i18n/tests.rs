use super::*;
use crate::LivecellRuntime;

fn locale(tag: &str) -> Locale {
    Locale::parse(tag).unwrap()
}

fn catalog() -> Catalog {
    Catalog::builder()
        .add_ftl("en", "greeting = Hello\nfarewell = Bye\n")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好\nonly-zh = 只有中文\n")
        .unwrap()
        .build()
}

#[test]
fn text_messages_resolve_in_the_render_locale() {
    let catalog = catalog();
    let zh = locale("zh-CN");
    let ctx = crate::RenderCtx::new("p", 0).with_locale(&zh, Some(&catalog));
    assert_eq!(Text::msg("greeting").resolve(&ctx), "你好");
    assert_eq!(Text::from("literal").resolve(&ctx), "literal");
    const GREETING: Text = Text::literal("greeting");
    assert_eq!(GREETING.resolve(&ctx), "greeting");
    assert_eq!(GREETING, Text::plain("greeting"));
    assert_eq!(ctx.locale(), &zh);
    let bare = crate::RenderCtx::new("p", 0);
    assert_eq!(bare.locale().as_str(), "en");
    assert_eq!(Text::msg("greeting").resolve(&bare), "greeting");
    assert_eq!(
        Text::msg("greeting").resolve(&Language::from(zh.clone())),
        "greeting"
    );
}

/// ctx 是值、`&` 或 `&mut` 时取文案都写 `&ctx`，三种引用给出同一个 locale 与目录。
#[test]
fn a_reference_to_a_page_language_reads_the_same_page() {
    let catalog = catalog();
    let zh = locale("zh-CN");
    let mut value = crate::RenderCtx::new("p", 0).with_locale(&zh, Some(&catalog));
    assert_eq!(app_text(&value, "greeting", &[]), "你好");
    let shared = &value;
    assert_eq!(app_text(&shared, "greeting", &[]), "你好");
    let exclusive = &mut value;
    assert_eq!(app_text(&exclusive, "greeting", &[]), "你好");
    assert_eq!(PageLanguage::locale(&exclusive), &zh);
}

/// 内置文案的查找顺序对每种 `PageLanguage` 相同：没有应用目录时取内置目录；
/// 带目录时这种语言的应用条目优先，没写的语言仍取内置文案，内置也没有的语言回到英文。
#[test]
fn builtin_text_reads_the_application_entry_of_the_page_locale_first() {
    let builtin = Catalog::builder()
        .add_ftl("en", "save = Save")
        .unwrap()
        .add_ftl("zh-CN", "save = 保存")
        .unwrap()
        .build();
    let app = Catalog::builder()
        .add_ftl("en", "save = Store")
        .unwrap()
        .add_ftl("ja", "save = 保存する")
        .unwrap()
        .build();
    let (en, zh, ja, fr) = (Locale::en(), locale("zh-CN"), locale("ja"), locale("fr"));
    let bare = |locale: &Locale| Language::from(locale.clone());
    assert_eq!(builtin_text(&bare(&zh), &builtin, "save", &[]), "保存");
    assert_eq!(builtin_text(&bare(&en), &builtin, "save", &[]), "Save");
    for (tag, expected) in [
        (&en, "Store"),
        (&zh, "保存"),
        (&ja, "保存する"),
        (&fr, "Save"),
    ] {
        let page = crate::RenderCtx::new("p", 0).with_locale(tag, Some(&app));
        assert_eq!(
            builtin_text(&page, &builtin, "save", &[]),
            expected,
            "{tag}"
        );
    }
}

/// runtime 装入的目录与 HTTP i18n plugin 同一回退口径：先默认 locale，再 `en`，最后 key 本身。
#[test]
fn the_installed_catalog_falls_back_to_the_default_locale_and_installs_once() {
    let runtime = LivecellRuntime::default();
    let (zh, fr) = (locale("zh-CN"), locale("fr"));
    assert_eq!(runtime.default_locale(), Locale::en());
    assert_eq!(runtime.supported_locales(), [Locale::en()]);
    let fallbackless = runtime.i18n(catalog(), zh.clone(), vec![Locale::en(), fr.clone()]);
    assert_eq!(
        fallbackless.err(),
        Some(I18nError::DefaultUnsupported("zh-CN".into()))
    );
    runtime
        .i18n(catalog(), zh.clone(), vec![zh.clone(), Locale::en()])
        .unwrap();
    assert_eq!(
        runtime.i18n(Catalog::empty(), Locale::en(), vec![Locale::en()]),
        Err(I18nError::AlreadyInstalled)
    );
    let installed = runtime.catalog().unwrap();
    assert_eq!(installed.fallback(), &zh);
    assert_eq!(installed.message(&fr, "greeting"), "你好");
    assert_eq!(installed.message(&Locale::en(), "only-zh"), "只有中文");
    assert_eq!(installed.message(&zh, "farewell"), "Bye");
    assert_eq!(installed.message(&zh, "nowhere"), "nowhere");
    assert_eq!(installed.missing_total(), vec![(zh.clone(), 1)]);
    let inputs = LocaleInputs {
        accept_language: Some("fr;q=0.9, en;q=0.4"),
        ..LocaleInputs::default()
    };
    assert_eq!(runtime.negotiate_locale(inputs), Locale::en());
    assert_eq!(runtime.negotiate_locale(LocaleInputs::default()), zh);
}

/// 页面之外从 runtime 取的 `Language` 带着装入的应用目录，取文案与页面同一结果，集合外的语言与 mount 一样回到默认值；装目录之前没有应用目录。
#[test]
fn the_runtime_language_carries_the_installed_catalog() {
    let runtime = LivecellRuntime::default();
    let zh = locale("zh-CN");
    assert!(runtime.language(zh.clone()).catalog().is_none());
    runtime
        .i18n(catalog(), Locale::en(), vec![Locale::en(), zh.clone()])
        .unwrap();
    let language = runtime.language(zh.clone());
    assert_eq!(language.locale(), &zh);
    assert_eq!(runtime.language(locale("fr")).locale(), &Locale::en());
    assert_eq!(app_text(&language, "greeting", &[]), "你好");
    assert_eq!(Text::msg("greeting").resolve(&language), "你好");
    let page = crate::RenderCtx::new("p", 0).with_locale(&zh, runtime.catalog());
    assert_eq!(app_text(&language, "farewell", &[]), page.t("farewell"));
}
