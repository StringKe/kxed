use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::openapi::{OpenApiConfig, OpenApiPlugin};

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<OpenApiConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

#[test]
fn defaults_serve_the_document_without_a_reference_page() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<OpenApiConfig>()
        .unwrap();
    assert_eq!(config.path, "/openapi.json");
    assert_eq!(config.docs_path, None);
    assert_eq!(
        (config.title.as_str(), config.version.as_str()),
        ("API", "1.0.0")
    );
}

/// `.env` 的 `KXED__OPENAPI__TITLE` 覆盖 `config/openapi.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let file = "title = \"From file\"\ndocs_path = \"/docs\"\n";
    std::fs::write(root.path().join("config/openapi.toml"), file).unwrap();
    std::fs::write(root.path().join(".env"), "KXED__OPENAPI__TITLE=From-env\n").unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let from_file = loader().load().unwrap().config::<OpenApiConfig>().unwrap();
    assert_eq!(from_file.title, "From file");
    let from_env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<OpenApiConfig>()
        .unwrap();
    assert_eq!(from_env.title, "From-env");
    assert_eq!(from_env.docs_path.as_deref(), Some("/docs"));
}

#[test]
fn malformed_paths_and_misspelled_keys_are_rejected() {
    for (key, value) in [
        ("openapi.path", "openapi.json"),
        ("openapi.path", "/"),
        ("openapi.path", "/api/"),
        ("openapi.path", "/{doc}"),
        ("openapi.path", "/a\"b"),
        ("openapi.path", "/metrics"),
        ("openapi.docs_path", "/openapi.json"),
        ("openapi.title", " "),
    ] {
        let message = section_error(key, value);
        let field = key.rsplit('.').next().unwrap();
        assert!(message.contains(field), "{key}={value}: {message}");
    }
    let message = section_error("openapi.doc_path", "/docs");
    assert!(message.contains("doc_path"), "{message}");
}

/// `config check` 预检与启动对同一份错误配置给出同一结论，启动按配置错误失败。
#[tokio::test]
async fn the_config_check_and_startup_reject_the_same_path() {
    let config = ConfigLoader::testing()
        .with_override("openapi.path", "/healthz")
        .and_then(|loader| loader.load());
    let checked = match config {
        Ok(config) => OpenApiPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()))
            .expect_err("the config check rejects it")
            .to_string(),
        Err(error) => error.to_string(),
    };
    assert!(checked.contains("/healthz"), "{checked}");
    let error = PluginHarness::new()
        .config_override("openapi.path", "/healthz")
        .plugin(OpenApiPlugin::new())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(error.to_string().contains("/healthz"), "{error}");
}

/// 参考页与文档同一路径是跨字段的错误，预检与启动同样拒绝。
#[tokio::test]
async fn the_config_check_and_startup_reject_a_reference_page_on_the_document_path() {
    let path = "/api/openapi.json";
    let config = ConfigLoader::testing()
        .with_override("openapi.path", path)
        .and_then(|loader| loader.with_override("openapi.docs_path", path))
        .and_then(|loader| loader.load());
    let checked = match config {
        Ok(config) => OpenApiPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()))
            .expect_err("the config check rejects it")
            .to_string(),
        Err(error) => error.to_string(),
    };
    assert!(
        checked.contains("docs_path must differ from path"),
        "{checked}"
    );
    let error = PluginHarness::new()
        .config_override("openapi.path", path)
        .config_override("openapi.docs_path", path)
        .plugin(OpenApiPlugin::new())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(
        error
            .to_string()
            .contains("docs_path must differ from path"),
        "{error}"
    );
}
