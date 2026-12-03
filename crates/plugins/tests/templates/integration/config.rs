use crate::support::{harness_for, Fixture};
use kxed_core::ConfigLoader;
use kxed_plugins::templates::{TemplatesConfig, TemplatesPlugin};
use std::path::Path;

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<TemplatesConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

#[test]
fn defaults_read_templates_from_the_working_directory_without_reloading() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<TemplatesConfig>()
        .unwrap();
    assert_eq!(config.dir, Path::new("templates"));
    assert!(!config.autoreload);
}

/// `.env` 的 `KXED__TEMPLATES__DIR` 覆盖 `config/templates.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/templates.toml"),
        "dir = \"from-file\"\nautoreload = true\n",
    )
    .unwrap();
    std::fs::write(root.path().join(".env"), "KXED__TEMPLATES__DIR=from-env\n").unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader()
        .load()
        .unwrap()
        .config::<TemplatesConfig>()
        .unwrap();
    assert_eq!(file.dir, Path::new("from-file"));
    assert!(file.autoreload);
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<TemplatesConfig>()
        .unwrap();
    assert_eq!(env.dir, Path::new("from-env"));
    assert!(env.autoreload);
}

#[test]
fn misspelled_keys_and_an_empty_dir_are_rejected() {
    for key in ["templates.directory", "templates.auto_reload"] {
        let message = section_error(key, "x");
        assert!(
            message.contains(key.rsplit('.').next().unwrap()),
            "{message}"
        );
    }
    assert!(section_error("templates.dir", "").contains("dir must not be empty"));
    section_error("templates.autoreload", [1]);
}

#[test]
fn the_template_directory_must_match_across_the_cluster() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "templates")
        .expect("templates section is registered");
    assert_eq!(check.cluster_consistent, ["dir"]);
}

#[tokio::test]
async fn a_missing_or_non_directory_path_fails_start() {
    let fixture = Fixture::new(&[("page.html", "x")]);
    for dir in [
        fixture.root.path().join("absent"),
        fixture.dir().join("page.html"),
    ] {
        let error = harness_for(&dir)
            .plugin(TemplatesPlugin::new())
            .boot()
            .await
            .err()
            .expect("start fails closed");
        assert!(error.to_string().contains("templates.dir"), "{error}");
    }
}

#[cfg(not(feature = "templates-autoreload"))]
#[tokio::test]
async fn autoreload_without_the_feature_fails_start() {
    let fixture = Fixture::new(&[]);
    let error = fixture
        .harness()
        .config_override("templates.autoreload", true)
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .err()
        .expect("autoreload needs the crate feature");
    assert!(error.to_string().contains("autoreload"), "{error}");
}

#[test]
fn sites_section_parses_dir_error_pages_and_fallback_default() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/templates.toml"),
        "dir = \"templates\"\n[sites.brand_a]\ndir = \"templates/brand_a\"\nerror_pages = \"brand_a_errors\"\n[sites.brand_b]\ndir = \"templates/brand_b\"\nfallback_to_default = false\n",
    )
    .unwrap();
    let config = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap()
        .config::<TemplatesConfig>()
        .unwrap();
    let brand_a = config.sites.get("brand_a").expect("brand_a site config");
    assert_eq!(brand_a.dir.as_deref(), Some(Path::new("templates/brand_a")));
    assert_eq!(brand_a.error_pages.as_deref(), Some("brand_a_errors"));
    assert!(brand_a.fallback_to_default);

    let brand_b = config.sites.get("brand_b").expect("brand_b site config");
    assert_eq!(brand_b.dir.as_deref(), Some(Path::new("templates/brand_b")));
    assert_eq!(brand_b.error_pages, None);
    assert!(!brand_b.fallback_to_default);
}
