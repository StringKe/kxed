use super::*;
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::json;
use std::fs;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
struct ServerConfig {
    port: u16,
    label: String,
}

#[derive(Debug, Deserialize)]
struct NumericSecret {
    #[serde(rename = "token")]
    _token: Secret<u64>,
}

#[derive(Debug, Deserialize)]
struct AlternateServerConfig {
    #[allow(dead_code)]
    port: u16,
    #[allow(dead_code)]
    label: String,
    #[allow(dead_code)]
    porrt: u16,
}

impl ConfigSection for NumericSecret {
    const NAMESPACE: &'static str = "security";
}

impl ConfigSection for ServerConfig {
    const NAMESPACE: &'static str = "server";

    fn defaults() -> serde_json::Value {
        json!({ "port": 1000, "label": "compiled" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.port == 0 {
            Err(ConfigError::section(
                Self::NAMESPACE,
                "port must be nonzero",
            ))
        } else {
            Ok(())
        }
    }
}

impl ConfigSection for AlternateServerConfig {
    const NAMESPACE: &'static str = "server";
}

#[test]
fn sources_follow_the_documented_precedence() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config/environments/production")).unwrap();
    fs::write(
        root.path().join("config/server.toml"),
        "port = 2000\nlabel = \"file\"\n",
    )
    .unwrap();
    fs::write(
        root.path()
            .join("config/environments/production/server.toml"),
        "port = 3000\nlabel = \"environment-file\"\n",
    )
    .unwrap();
    fs::write(root.path().join(".env"), "KXED__SERVER__PORT=4000\n").unwrap();
    fs::write(
        root.path().join(".env.production"),
        "KXED__SERVER__PORT=5000\n",
    )
    .unwrap();

    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .environment("production")
        .unwrap()
        .with_override("server.port", 6000)
        .unwrap()
        .load()
        .unwrap();
    let server = repository.section::<ServerConfig>().unwrap();
    assert_eq!(server.port, 6000);
    assert_eq!(server.label, "environment-file");
    assert_eq!(repository.environment(), "production");
}

#[test]
fn typed_sections_are_validated_and_cached() {
    let repository = ConfigLoader::testing().load().unwrap();
    let first = repository.section::<ServerConfig>().unwrap();
    let second = repository.section::<ServerConfig>().unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(first.port, 1000);

    let invalid = ConfigLoader::testing()
        .with_override("server.port", 0)
        .unwrap()
        .load()
        .unwrap();
    assert!(invalid
        .section::<ServerConfig>()
        .unwrap_err()
        .to_string()
        .contains("port must be nonzero"));
}

#[test]
fn namespace_has_exactly_one_typed_schema_owner() {
    let repository = ConfigLoader::testing()
        .with_override("server.porrt", 3000)
        .unwrap()
        .load()
        .unwrap();
    let malformed = repository.section::<ServerConfig>().unwrap_err();
    assert!(malformed.to_string().contains("porrt"));

    let error = repository.section::<AlternateServerConfig>().unwrap_err();
    assert!(matches!(error, ConfigError::NamespaceOwner { .. }));
    assert!(error.to_string().contains("server"));
    assert!(error.to_string().contains("ServerConfig"));
    assert!(error.to_string().contains("AlternateServerConfig"));
}

#[test]
fn typed_section_rejects_unknown_file_field() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    fs::write(
        root.path().join("config/server.toml"),
        "port = 2000\nlabel = \"file\"\nporrt = 3000\n",
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    let error = repository.section::<ServerConfig>().unwrap_err();
    assert!(error.to_string().contains("porrt"), "{error}");
}

#[test]
fn programmatic_layers_create_nested_paths() {
    let repository = ConfigLoader::testing()
        .with_default("plugins.cache.capacity", 1024)
        .unwrap()
        .with_override("plugins.cache.capacity", 2048)
        .unwrap()
        .load()
        .unwrap();
    let plugins = repository.get::<serde_json::Value>("plugins").unwrap();
    assert_eq!(plugins["cache"]["capacity"], 2048);
}

#[test]
fn nested_plugin_files_use_their_relative_namespace() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config/plugins")).unwrap();
    fs::write(
        root.path().join("config/plugins/cache.toml"),
        "capacity = 2048\n",
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    assert_eq!(
        repository.get::<usize>("plugins.cache.capacity").unwrap(),
        2048
    );
}

#[test]
fn inactive_environment_directories_never_enter_the_repository() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config/environments/staging")).unwrap();
    fs::create_dir_all(root.path().join("config/environments/production")).unwrap();
    fs::write(
        root.path().join("config/environments/staging/server.toml"),
        "port = 3000\nlabel = \"staging\"\n",
    )
    .unwrap();
    fs::write(
        root.path()
            .join("config/environments/production/server.toml"),
        "port = 4000\nlabel = \"production\"\n",
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .environment("production")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(repository.section::<ServerConfig>().unwrap().port, 4000);
    assert!(!repository.contains("environments.staging.server").unwrap());
}

#[test]
fn process_environment_can_select_the_config_directory() {
    const CHILD_ROOT: &str = "KXED_CORE_CONFIG_DIR_CHILD_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let repository = ConfigLoader::new()
            .root(root)
            .read_dotenv(false)
            .load()
            .unwrap();
        assert_eq!(repository.section::<ServerConfig>().unwrap().port, 4700);
        return;
    }
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("mounted-secrets")).unwrap();
    fs::write(
        root.path().join("mounted-secrets/server.toml"),
        "port = 4700\nlabel = \"mounted\"\n",
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("process_environment_can_select_the_config_directory")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("KXED_CONFIG_DIR", "mounted-secrets")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn secret_values_are_redacted_by_formatters() {
    let secret = SecretString::from("private-token");
    assert!(format!("{secret:?}").contains("[REDACTED]"));
    assert!(!format!("{secret:?}").contains("private-token"));
    assert_eq!(secret.expose_secret(), "private-token");

    let repository = ConfigLoader::testing()
        .with_override("security.token", "private-token")
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<NumericSecret>()
        .unwrap_err()
        .to_string();
    assert!(!error.contains("private-token"));
    assert!(error.contains("key `security.token`"), "{error}");
}

#[test]
fn legacy_environment_is_rejected_with_a_replacement() {
    const CHILD: &str = "KXED_CORE_LEGACY_ENV_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let error = ConfigLoader::new()
            .read_files(false)
            .read_dotenv(false)
            .load()
            .unwrap_err();
        assert!(error.to_string().contains("KXED__SERVER__HTTP__BIND"));
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("legacy_environment_is_rejected_with_a_replacement")
        .arg("--nocapture")
        .env(CHILD, "1")
        .env("HTTP_BIND", "127.0.0.1:0")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn process_environment_and_explicit_overrides_are_highest_precedence() {
    const CHILD_ROOT: &str = "KXED_CORE_PRECEDENCE_CHILD_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let loader = ConfigLoader::new()
            .root(root)
            .read_files(false)
            .environment("production")
            .unwrap();
        let process = loader.load().unwrap();
        assert_eq!(process.section::<ServerConfig>().unwrap().port, 5500);

        let explicit = ConfigLoader::new()
            .root(std::env::var_os(CHILD_ROOT).unwrap())
            .read_files(false)
            .environment("production")
            .unwrap()
            .with_override("server.port", 6000)
            .unwrap()
            .load()
            .unwrap();
        assert_eq!(explicit.section::<ServerConfig>().unwrap().port, 6000);
        return;
    }
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join(".env.production"),
        "KXED__SERVER__PORT=5000\n",
    )
    .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("process_environment_and_explicit_overrides_are_highest_precedence")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("KXED__SERVER__PORT", "5500")
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn typed_section_rejects_unknown_process_environment_field() {
    const CHILD: &str = "KXED_CORE_UNKNOWN_TYPED_ENV_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let repository = ConfigLoader::new()
            .read_files(false)
            .read_dotenv(false)
            .load()
            .unwrap();
        let error = repository.section::<ServerConfig>().unwrap_err();
        assert!(error.to_string().contains("porrt"), "{error}");
        return;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("typed_section_rejects_unknown_process_environment_field")
        .arg("--nocapture")
        .env(CHILD, "1")
        .env("KXED__SERVER__PORRT", "3000")
        .status()
        .unwrap();
    assert!(status.success());
}
