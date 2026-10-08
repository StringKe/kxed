use crate::support::{boot_error, preflight, Fixture};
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

/// 每个 case 都要求预检报出具体原因，并且启动失败的错误包含预检的完整消息：两处是同一结论，不只是都提到 i18n。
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
        (absent.as_path(), &[], "cannot read"),
        (syntax_dir.as_path(), &[], "syntax errors"),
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
            &[],
            "default_locale en must be one of them",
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
    preflight(&english_dir, &[]).expect("a valid catalog passes the config check");
}

/// `supported` 为空时取目录下全部语言；只建非默认语言的目录时，把默认语言改成它即可启动。
#[tokio::test]
async fn an_empty_supported_list_needs_a_directory_for_the_default_locale() {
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
