use crate::support::{harness_for, Fixture};
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::ConfigLoader;
use kxed_plugin_i18n::{I18n, I18nConfig, I18nPlugin, Locale};
use std::path::Path;

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .section::<I18nConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

#[test]
fn defaults_read_every_locale_under_locales_with_english_as_default() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .section::<I18nConfig>()
        .unwrap();
    assert_eq!(config.dir, Path::new("locales"));
    assert_eq!(config.default_locale, "en");
    assert!(config.supported.is_empty());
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
    let file = loader().load().unwrap().section::<I18nConfig>().unwrap();
    assert_eq!(file.supported, ["zh-CN"]);
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .section::<I18nConfig>()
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

#[tokio::test]
async fn a_broken_catalog_fails_the_type_check_and_start() {
    let missing = Fixture::new(&[("en", "greeting = Hello")]);
    let syntax = Fixture::new(&[("en", "greeting = {")]);
    let cases = [
        (missing.root.path().join("absent"), vec![]),
        (syntax.dir(), vec![]),
        (missing.dir(), vec!["en", "fr"]),
    ];
    for (dir, supported) in cases {
        let config = ConfigLoader::testing()
            .with_override("i18n.dir", dir.to_str().unwrap())
            .and_then(|loader| loader.with_override("i18n.supported", &supported))
            .and_then(|loader| loader.load())
            .unwrap();
        let checked = I18nPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()));
        assert!(checked.unwrap_err().to_string().contains("i18n"), "{dir:?}");
        let error = harness_for(&dir)
            .config_override("i18n.supported", supported)
            .plugin(I18nPlugin::new())
            .boot()
            .await
            .err()
            .expect("start fails closed");
        assert!(error.to_string().contains("i18n"), "{error}");
    }
}

#[tokio::test]
async fn an_empty_supported_list_takes_every_locale_directory() {
    let fixture = Fixture::standard();
    let mut running = fixture
        .harness()
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    let i18n = running.require_state::<I18n>().unwrap();
    assert_eq!(
        i18n.supported(),
        [Locale::en(), Locale::parse("zh-CN").unwrap()]
    );
    running.shutdown().await.unwrap();
}
