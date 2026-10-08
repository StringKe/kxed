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
    assert_eq!(Text::msg("greeting").resolve_in(None, &zh), "greeting");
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
