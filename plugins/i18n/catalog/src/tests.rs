use super::*;
use std::fs;

const EN: &str = "hello = Hello
items = { $count ->
    [one] One item
   *[other] { $count } items
}
";

fn sample() -> I18n {
    let catalog = Catalog::builder()
        .add_ftl("en", EN)
        .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好"))
        .expect("catalog")
        .build();
    let zh = Locale::parse("zh-CN").expect("zh-CN");
    I18n::new(catalog, Locale::en(), vec![Locale::en(), zh]).expect("i18n")
}

#[test]
fn cookie_wins_over_viewer_and_accept_language_and_unknown_sources_fall_through() {
    let i18n = sample();
    let pick = |cookie, viewer, accept_language| {
        i18n.negotiate(LocaleInputs {
            cookie,
            viewer,
            accept_language,
        })
        .to_string()
    };
    assert_eq!(pick(Some("zh-CN"), Some("en"), Some("en")), "zh-CN");
    assert_eq!(pick(Some("fr"), Some("zh-CN"), Some("en")), "zh-CN");
    assert_eq!(
        pick(None, None, Some("fr-FR,zh-CN;q=0.8,en;q=0.5")),
        "zh-CN"
    );
    assert_eq!(pick(Some("not a tag"), None, Some("de")), "en");
    let oversized = format!("zh-CN,{}", "x".repeat(MAX_ACCEPT_LANGUAGE_BYTES));
    assert_eq!(pick(None, None, Some(&oversized)), "en");
}

#[test]
fn missing_keys_fall_back_to_the_default_locale_then_to_the_key() {
    let i18n = sample();
    let zh = Locale::parse("zh-CN").expect("zh-CN");
    assert_eq!(i18n.t(&zh, "hello"), "你好");
    let count = [("count", MessageArg::from(3_i64))];
    assert_eq!(i18n.t_with(&zh, "items", &count), "3 items");
    let one = [("count", MessageArg::from(1_i64))];
    assert_eq!(i18n.t_with(&Locale::en(), "items", &one), "One item");
    assert_eq!(i18n.t(&zh, "absent"), "absent");
    assert_eq!(i18n.t(&zh, "absent"), "absent");
    assert_eq!(i18n.catalog().missing_total(), vec![(zh, 2)]);
}

#[test]
fn construction_rejects_an_unsupported_default_and_a_locale_without_catalog() {
    let catalog = || {
        Catalog::builder()
            .add_ftl("en", "hello = Hello")
            .expect("en")
            .build()
    };
    let fr = Locale::parse("fr").expect("fr");
    assert_eq!(
        I18n::new(catalog(), fr.clone(), vec![Locale::en()]).unwrap_err(),
        I18nError::DefaultUnsupported("fr".into())
    );
    assert_eq!(
        I18n::new(catalog(), Locale::en(), vec![Locale::en(), fr]).unwrap_err(),
        I18nError::MissingCatalog("fr".into())
    );
    assert!(matches!(
        Catalog::builder().add_ftl("en", "hello = {"),
        Err(I18nError::Syntax { .. })
    ));
    let duplicate = Catalog::builder()
        .add_ftl("en", "hello = A")
        .and_then(|builder| builder.add_ftl("en", "hello = B"));
    assert!(matches!(duplicate, Err(I18nError::Duplicate { .. })));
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
    let chinese = Locale::parse("zh-CN").unwrap();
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
