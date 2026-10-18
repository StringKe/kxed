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
    assert_eq!(ctx.locale(), &zh);
    let bare = crate::RenderCtx::new("p", 0);
    assert_eq!(bare.locale().as_str(), "en");
    assert_eq!(Text::msg("greeting").resolve(&bare), "greeting");
    assert_eq!(Text::msg("greeting").resolve(&zh), "greeting");
}

/// 内置文案的查找顺序对每种 `PageLanguage` 相同：只给 `Locale` 时没有应用目录，取内置目录；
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
    assert_eq!(builtin_text(&zh, &builtin, "save", &[]), "保存");
    assert_eq!(builtin_text(&en, &builtin, "save", &[]), "Save");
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
