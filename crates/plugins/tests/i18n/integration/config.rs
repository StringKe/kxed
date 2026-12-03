use crate::support::{boot_error, preflight, Fixture};
use kxed_core::ConfigLoader;
use kxed_plugins::i18n::{I18n, I18nConfig, I18nPlugin, Locale};
use std::path::Path;

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<I18nConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

#[test]
fn defaults_negotiate_only_english_from_the_locales_directory() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<I18nConfig>()
        .unwrap();
    assert_eq!(config.dir, Path::new("locales"));
    assert_eq!(config.default_locale, "en");
    assert_eq!(config.supported, ["en"]);
}

/// `.env` 的 `KXED__I18N__SUPPORTED` 用逗号分隔文本覆盖 `config/i18n.toml` 的列表，其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/i18n.toml"),
        "dir = \"from-file\"\ndefault_locale = \"zh-CN\"\nsupported = [\"zh-CN\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__I18N__SUPPORTED=\"zh-CN, en\"\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap().config::<I18nConfig>().unwrap();
    assert_eq!(file.supported, ["zh-CN"]);
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<I18nConfig>()
        .unwrap();
    assert_eq!(env.dir, Path::new("from-file"));
    assert_eq!(env.default_locale, "zh-CN");
    assert_eq!(env.supported, ["zh-CN", "en"]);
}

#[test]
fn invalid_values_and_misspelled_keys_are_rejected() {
    assert!(section_error("i18n.directory", "x").contains("directory"));
    assert!(section_error("i18n.dir", "").contains("dir must not be empty"));
    assert!(section_error("i18n.default_locale", "not a tag").contains("default_locale"));
    assert!(section_error("i18n.supported", ["en", "??"]).contains("supported"));
    let message = section_error("i18n.supported", ["zh-CN"]);
    assert!(message.contains("must be listed in supported"), "{message}");
    let empty = section_error("i18n.supported", Vec::<String>::new());
    assert!(empty.contains("must be listed in supported"), "{empty}");
}

#[test]
fn the_catalog_settings_must_match_across_the_cluster() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "i18n")
        .expect("i18n section is registered");
    assert_eq!(
        check.cluster_consistent,
        ["dir", "default_locale", "supported"]
    );
}

/// 每个 case 都要求预检报出具体原因，启动失败的错误包含预检的完整消息并归为配置错误：两处是同一结论、同一类别。
#[tokio::test]
async fn the_config_check_and_start_reject_a_broken_catalog_with_the_same_reason() {
    let english = Fixture::new(&[("en", "greeting = Hello")]);
    let syntax = Fixture::new(&[("en", "greeting = {")]);
    let empty = Fixture::new(&[]);
    let chinese_only = Fixture::new(&[("zh-CN", "greeting = 你好")]);
    let absent = english.root.path().join("absent");
    let (syntax_dir, english_dir) = (syntax.dir(), english.dir());
    let (empty_dir, chinese_dir) = (empty.dir(), chinese_only.dir());
    let cases: [(&Path, &[&str], &str); 5] = [
        (absent.as_path(), &["en"], "cannot read"),
        (syntax_dir.as_path(), &["en"], "syntax errors"),
        (
            english_dir.as_path(),
            &["en", "fr"],
            "supported locale fr has no catalog",
        ),
        (
            empty_dir.as_path(),
            &["en"],
            "has no <locale>/*.ftl catalogs",
        ),
        (
            chinese_dir.as_path(),
            &["en"],
            "supported locale en has no catalog",
        ),
    ];
    for (dir, supported, reason) in cases {
        let checked = preflight(dir, supported).expect_err("the config check fails");
        assert!(checked.contains(reason), "{dir:?}: {checked}");
        assert!(checked.contains("i18n: catalog"), "{checked}");
        let booted = boot_error(dir, supported).await;
        assert!(
            booted.contains(&checked),
            "{dir:?}\ncheck: {checked}\nboot: {booted}"
        );
    }
    preflight(&english_dir, &["en"]).expect("a valid catalog passes the config check");
}

/// 只建非默认语言的目录时，把默认语言与 `supported` 都改成它即可启动。
#[tokio::test]
async fn a_catalog_without_english_starts_once_the_default_locale_is_listed() {
    let chinese_only = Fixture::new(&[("zh-CN", "greeting = 你好")]);
    let mut running = chinese_only
        .harness()
        .config_override("i18n.default_locale", "zh-CN")
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let i18n = running.require_state::<I18n>().unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(i18n.supported(), std::slice::from_ref(&zh));
    assert_eq!(i18n.default_locale(), &zh);
    assert_eq!(i18n.t(&Locale::en(), "greeting"), "你好");
    running.shutdown().await.unwrap();
}

/// `supported` 列出的语言就是可协商集合，目录里多出的语言不参与协商。
#[tokio::test]
async fn the_supported_list_is_the_negotiable_set() {
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .config_override("i18n.supported", ["en"])
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let i18n = running.require_state::<I18n>().unwrap();
    assert_eq!(i18n.supported(), [Locale::en()]);
    assert_eq!(
        i18n.negotiate(kxed_plugins::i18n::LocaleInputs {
            accept_language: Some("zh-CN"),
            ..Default::default()
        }),
        Locale::en()
    );
    running.shutdown().await.unwrap();
}

#[test]
fn sites_section_parses_site_catalog_directories() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/i18n.toml"),
        "dir = \"locales\"\ndefault_locale = \"en\"\nsupported = [\"en\", \"zh-CN\"]\n[sites.brand_a]\ndir = \"locales/brand_a\"\n",
    )
    .unwrap();
    let config = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap()
        .config::<I18nConfig>()
        .unwrap();
    let brand_a = config.sites.get("brand_a").expect("brand_a i18n site");
    assert_eq!(brand_a.dir.as_deref(), Some(Path::new("locales/brand_a")));
}
