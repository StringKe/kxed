use super::releasing::check;

fn manifest(name: &str, sections: &str) -> (String, String) {
    (
        format!("plugins/{name}/Cargo.toml"),
        format!("[package]\nname = \"{name}\"\n\n{sections}"),
    )
}

fn manifests() -> Vec<(String, String)> {
    vec![
        manifest("kxed-core", ""),
        manifest("kxed-livecell", "[dev-dependencies]\nkxed-core.workspace = true\n"),
        manifest("kxed-plugin-redis", "[dependencies]\nkxed-core.workspace = true\n"),
        manifest(
            "kxed-plugin-cache",
            "[dependencies]\nkxed-plugin-redis = { workspace = true, optional = true }\n",
        ),
        manifest(
            "kxed-unix",
            "[target.'cfg(unix)'.dependencies]\nredis = { package = \"kxed-plugin-redis\", workspace = true }\n",
        ),
        (
            "crates/smoke/Cargo.toml".to_owned(),
            "[package]\nname = \"kxed-private\"\npublish = false\n\n[dependencies]\nkxed-plugin-cache.workspace = true\n".to_owned(),
        ),
    ]
}

const ORDER: &str = "| 顺序 | crate |\n|---|---|\n| 0 | `kxed-fred`（在 `third_party/fred` 运行） |\n| 1 | `kxed-core` |\n| 2 | `kxed-livecell`、`kxed-plugin-redis` |\n| 3 | `kxed-plugin-cache`、`kxed-unix` |\n";

#[test]
fn rows_follow_normal_optional_dev_target_and_renamed_dependencies() {
    assert_eq!(check(ORDER, &manifests()), Vec::<String>::new());
}

#[test]
fn a_crate_in_the_row_of_its_dependency_fails_with_the_expected_row() {
    let same_row = ORDER
        .replace(
            "`kxed-plugin-redis` |",
            "`kxed-plugin-redis`、`kxed-plugin-cache` |",
        )
        .replace("| `kxed-plugin-cache`、`kxed-unix` |", "| `kxed-unix` |");
    let failures = check(&same_row, &manifests());
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("`kxed-plugin-cache` is in row 2") && failures[0].contains("row 3"),
        "{failures:?}"
    );
}

#[test]
fn omitted_and_unknown_crates_fail_while_unpublished_ones_are_ignored() {
    let edited = ORDER
        .replace("、`kxed-unix`", "")
        .replace("| `kxed-core` |", "| `kxed-core`、`kxed-gone` |");
    let failures = check(&edited, &manifests());
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("omits `kxed-unix` (row 3)")),
        "{failures:?}"
    );
    assert!(
        failures
            .iter()
            .any(|failure| failure.contains("`kxed-gone` is not a publishable workspace crate")),
        "{failures:?}"
    );
}
