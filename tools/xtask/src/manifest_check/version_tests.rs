use super::metadata::check_package_readme;
use super::version::{
    check_manifests, check_version_against_gate, parse_release_version, ReleaseStage,
    ACTIVE_RELEASE_STAGE,
};
use serde_json::json;
use toml::Table;

#[test]
fn three_tier_release_model_recognizes_alpha_beta_and_stable_while_locking_gate_to_alpha() {
    assert_eq!(ACTIVE_RELEASE_STAGE, ReleaseStage::Alpha);
    assert_eq!(
        parse_release_version("0.0.1-alpha"),
        Some(ReleaseStage::Alpha)
    );
    assert_eq!(
        parse_release_version("0.0.12-beta"),
        Some(ReleaseStage::Beta)
    );
    assert_eq!(parse_release_version("0.0.3"), Some(ReleaseStage::Stable));
    assert!(ReleaseStage::Alpha.is_prerelease());
    assert!(ReleaseStage::Beta.is_prerelease());
    assert!(!ReleaseStage::Stable.is_prerelease());

    for invalid in ["0.1.0", "1.0.0", "0.0.0-alpha", "0.0.01-alpha", "0.0.1-rc1"] {
        assert_eq!(parse_release_version(invalid), None, "{invalid}");
    }

    assert!(check_version_against_gate("0.0.1-alpha", ReleaseStage::Alpha).is_ok());
    assert!(check_version_against_gate("0.0.1-beta", ReleaseStage::Alpha).is_err());
    assert!(check_version_against_gate("0.0.1", ReleaseStage::Alpha).is_err());
    assert!(check_version_against_gate("0.0.1-beta", ReleaseStage::Beta).is_ok());
    assert!(check_version_against_gate("0.0.1", ReleaseStage::Stable).is_ok());
}

#[test]
fn non_alpha_or_mismatched_versions_and_invalid_metadata_fail() {
    let root = "[workspace.package]\nversion = \"0.0.1\"\nlicense = \"MIT\"\n[workspace.dependencies]\nkxed-core = { version = \"0.0.2-alpha\", path = \"crates/core\" }\n";
    let meta = json!({
        "workspace_members": ["kxed-core"],
        "packages": [{
            "id": "kxed-core",
            "name": "kxed-core",
            "version": "0.0.1",
            "publish": null,
            "license": "MIT",
            "repository": "https://github.com/StringKe/kxed",
            "homepage": "https://kxed.dev",
            "documentation": "https://docs.rs/wrong",
            "description": "kernel",
            "keywords": ["BadSlug!"],
            "categories": ["not-a-category"]
        }]
    });
    let found = check_manifests(root, &meta, &[], ReleaseStage::Alpha).unwrap();
    for expected in [
        "Release Stage Gate is locked to `alpha`",
        "[workspace.package] license `MIT` must be `MIT OR Apache-2.0`",
        "[workspace.dependencies] `kxed-core` version `0.0.2-alpha`",
        "kxed-core: documentation must be `https://docs.rs/kxed-core`",
        "keyword `BadSlug!`",
        "category `not-a-category`",
    ] {
        assert!(
            found.iter().any(|line| line.contains(expected)),
            "missing {expected} in {found:#?}"
        );
    }
}

#[test]
fn publishable_package_readme_checks_manifest_packaging_and_kxed_links() {
    let valid_readme = "Part of kxed: https://kxed.dev | https://github.com/StringKe/kxed | https://crates.io/crates/kxed\n";
    let valid_manifest: Table =
        "[package]\nname = \"kxed-demo\"\nreadme = \"README.md\"\nexclude = [\"tests/**\"]\n"
            .parse()
            .unwrap();
    let mut ok_found = Vec::new();
    check_package_readme(
        "kxed-demo",
        &valid_manifest,
        Some(valid_readme),
        &mut ok_found,
    );
    assert!(ok_found.is_empty(), "{ok_found:#?}");

    let include_manifest: Table =
        "[package]\nname = \"kxed-rpc-ts\"\nreadme = \"README.md\"\ninclude = [\"src/**\", \"README.md\", \"Cargo.toml\"]\n"
            .parse()
            .unwrap();
    let mut include_ok = Vec::new();
    check_package_readme(
        "kxed-rpc-ts",
        &include_manifest,
        Some(valid_readme),
        &mut include_ok,
    );
    assert!(include_ok.is_empty(), "{include_ok:#?}");

    let bad_manifest: Table =
        "[package]\nname = \"kxed-bad\"\nreadme = false\nexclude = [\"*.md\"]\ninclude = [\"src/**\", \"Cargo.toml\"]\n"
            .parse()
            .unwrap();
    let mut bad_found = Vec::new();
    check_package_readme(
        "kxed-bad",
        &bad_manifest,
        Some("standalone crate"),
        &mut bad_found,
    );
    for expected in [
        "kxed-bad: package.readme must be \"README.md\"",
        "kxed-bad: package.exclude `*.md` must not exclude README.md",
        "kxed-bad: package.include must include README.md",
        "kxed-bad: README.md must link to `https://kxed.dev`",
        "kxed-bad: README.md must link to `https://github.com/StringKe/kxed`",
        "kxed-bad: README.md must link to `https://crates.io/crates/kxed`",
    ] {
        assert!(
            bad_found.iter().any(|line| line.contains(expected)),
            "missing {expected} in {bad_found:#?}"
        );
    }

    let mut missing_readme = Vec::new();
    check_package_readme("kxed-missing", &valid_manifest, None, &mut missing_readme);
    assert!(
        missing_readme
            .iter()
            .any(|line| line.contains("kxed-missing: README.md is missing or empty")),
        "{missing_readme:#?}"
    );
}
