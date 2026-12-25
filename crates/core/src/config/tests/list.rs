use super::super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;

#[derive(Debug, Deserialize, PartialEq)]
struct Key {
    name: String,
    port: u16,
}

/// config 合并时丢弃空数组，未配置的列表靠 `serde(default)` 补空。
#[derive(Debug, Deserialize)]
struct Lists {
    #[serde(default)]
    origins: Vec<String>,
    #[serde(default)]
    ports: Vec<u16>,
    tags: Option<Vec<String>>,
    #[serde(default)]
    keys: Vec<Key>,
}

impl ConfigSection for Lists {
    const NAMESPACE: &'static str = "lists";

    fn defaults() -> Value {
        json!({ "origins": [], "ports": [], "keys": [] })
    }
}

fn load(dotenv: &str, file: Option<&str>) -> ConfigRepository {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join(".env"), dotenv).unwrap();
    if let Some(file) = file {
        fs::create_dir_all(root.path().join("config")).unwrap();
        fs::write(root.path().join("config/lists.toml"), file).unwrap();
    }
    ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap()
}

fn rejection(dotenv: &str) -> String {
    load(dotenv, None)
        .config::<Lists>()
        .unwrap_err()
        .to_string()
}

#[test]
fn comma_separated_text_fills_scalar_lists() {
    let repository = load(
        "KXED__LISTS__ORIGINS=\"https://a.example, https://b.example\"\nKXED__LISTS__PORTS=80,443\nKXED__LISTS__TAGS=blue\n",
        None,
    );
    let lists = repository.config::<Lists>().unwrap();
    assert_eq!(lists.origins, ["https://a.example", "https://b.example"]);
    assert_eq!(lists.ports, [80, 443]);
    assert_eq!(lists.tags.as_deref(), Some(&["blue".to_owned()][..]));
    assert_eq!(
        repository.get::<Vec<String>>("lists.origins").unwrap(),
        lists.origins
    );
}

#[test]
fn an_empty_value_is_an_empty_list() {
    let repository = load("KXED__LISTS__ORIGINS=\nKXED__LISTS__PORTS=  \n", None);
    let lists = repository.config::<Lists>().unwrap();
    assert!(lists.origins.is_empty());
    assert!(lists.ports.is_empty());
}

#[test]
fn an_empty_element_is_rejected_without_echoing_the_value() {
    for value in ["alpha,,beta", "alpha,beta,"] {
        let message = rejection(&format!("KXED__LISTS__ORIGINS={value}\n"));
        assert!(message.contains("`lists.origins`"), "{message}");
        assert!(message.contains("must not be empty"), "{message}");
        assert!(!message.contains("alpha"), "{message}");
    }
}

#[test]
fn indexed_keys_build_a_list_of_tables() {
    let repository = load(
        "KXED__LISTS__KEYS__1__NAME=backup\nKXED__LISTS__KEYS__1__PORT=2\nKXED__LISTS__KEYS__0__NAME=primary\nKXED__LISTS__KEYS__0__PORT=1\n",
        None,
    );
    let keys = &repository.config::<Lists>().unwrap().keys;
    assert_eq!(
        keys,
        &[
            Key {
                name: "primary".into(),
                port: 1
            },
            Key {
                name: "backup".into(),
                port: 2
            },
        ]
    );
}

#[test]
fn indexed_keys_must_be_contiguous_from_zero() {
    let message = rejection(
        "KXED__LISTS__KEYS__0__NAME=a\nKXED__LISTS__KEYS__0__PORT=1\nKXED__LISTS__KEYS__2__NAME=b\nKXED__LISTS__KEYS__2__PORT=2\n",
    );
    assert!(message.contains("contiguous from 0"), "{message}");
}

#[test]
fn an_environment_list_replaces_the_file_array() {
    let repository = load(
        "KXED__LISTS__PORTS=8080\n",
        Some("origins = \"https://file.example\"\nports = [80, 443]\n"),
    );
    let lists = repository.config::<Lists>().unwrap();
    assert_eq!(lists.ports, [8080]);
    assert_eq!(lists.origins, ["https://file.example"]);
}
