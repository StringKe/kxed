use super::super::*;
use serde::Deserialize;
use std::fs;

#[derive(Debug, Deserialize)]
struct Identity {
    node: String,
    version: String,
    port: u16,
    enabled: bool,
}

impl ConfigSection for Identity {
    const NAMESPACE: &'static str = "identity";
}

fn load_dotenv(contents: &str) -> ConfigRepository {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".env"), contents).unwrap();
    ConfigLoader::testing()
        .root(root.path())
        .read_dotenv(true)
        .load()
        .unwrap()
}

#[test]
fn environment_strings_keep_their_text_while_typed_fields_still_parse() {
    let repository = load_dotenv(
        "KXED__IDENTITY__NODE=00000000000000000000000000000010\n\
         KXED__IDENTITY__VERSION=1.10\n\
         KXED__IDENTITY__PORT=0080\n\
         KXED__IDENTITY__ENABLED=true\n",
    );
    let identity = repository.config::<Identity>().unwrap();
    assert_eq!(identity.node, "00000000000000000000000000000010");
    assert_eq!(identity.version, "1.10");
    assert_eq!(identity.port, 80);
    assert!(identity.enabled);
}

#[test]
fn a_fractional_environment_value_is_not_rounded_into_an_integer() {
    let repository = load_dotenv(
        "KXED__IDENTITY__NODE=a\nKXED__IDENTITY__VERSION=b\nKXED__IDENTITY__PORT=1.5\nKXED__IDENTITY__ENABLED=false\n",
    );
    let error = repository.config::<Identity>().unwrap_err();
    assert!(
        matches!(&error, ConfigError::Section { namespace, .. } if *namespace == "identity"),
        "{error:?}"
    );
}

#[test]
fn legacy_environment_is_rejected_only_inside_the_kxed_namespace() {
    const CHILD_ROOT: &str = "KXED_TEST_CORE_CHILD_LEGACY_ENV_ROOT";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let unrelated = ConfigLoader::new().root(&root).read_files(false).load();
        assert!(unrelated.is_ok(), "{:?}", unrelated.err());
        fs::write(
            std::path::Path::new(&root).join(".env"),
            "KXED__FABRIC__ROLE=all\n",
        )
        .unwrap();
        let error = ConfigLoader::new()
            .root(&root)
            .read_files(false)
            .load()
            .unwrap_err();
        assert!(
            error.to_string().contains("KXED__SERVER__PUBLIC__ENABLED"),
            "{error}"
        );
        return;
    }
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".env"), "ROLE=admin\nNODE_ID=3\n").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("legacy_environment_is_rejected_only_inside_the_kxed_namespace")
        .arg("--nocapture")
        .env(CHILD_ROOT, root.path())
        .env("POD_IP", "10.0.0.8")
        .env("HTTP_BIND", "127.0.0.1:0")
        .status()
        .unwrap();
    assert!(status.success());
}
