use super::{dependency, manifest};
use std::path::Path;

const VERSION: &str = "0.0.1-alpha";
const README: &str = "[dependencies]\nkxed = \"0.0.1-alpha\"\n";

fn guide(kxed: &str, extra: &str) -> String {
    format!(
        "[package]\nname = \"demo\"\nedition = \"2024\"\n\n[dependencies]\n{kxed}\nserde = \"1\"\n{extra}"
    )
}

fn check(manifest: &str) -> Vec<String> {
    dependency::check_against(manifest, README, VERSION)
}

#[test]
fn crates_io_string_and_table_version_forms_pass_without_patches() {
    for kxed in [
        "kxed = \"0.0.1-alpha\"",
        "kxed = { version = \"0.0.1-alpha\", features = [\"auth\", \"auth-postgres\"] }",
        "kxed = { version = \"0.0.1-alpha\", features = [\"seaorm-mysql\", \"search\"] }",
    ] {
        assert_eq!(check(&guide(kxed, "")), Vec::<String>::new(), "{kxed}");
    }
}

#[test]
fn git_dependencies_wrong_versions_or_patch_tables_fail() {
    let git_dep = check(&guide(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\" }",
        "",
    ));
    assert!(
        git_dep
            .iter()
            .any(|line| line.contains("must set `version = \"0.0.1-alpha\"`")),
        "{git_dep:#?}"
    );
    assert!(
        git_dep
            .iter()
            .any(|line| line.contains("must not set `git`")),
        "{git_dep:#?}"
    );

    let wrong = check(&guide("kxed = \"0.0.2-alpha\"", ""));
    assert_eq!(
        wrong,
        vec!["kxed version `0.0.2-alpha` must equal `0.0.1-alpha`"]
    );

    let patched = check(&guide(
        "kxed = \"0.0.1-alpha\"",
        "\n[patch.crates-io]\nsqlx-core = { path = \"../sqlx-core\" }\n",
    ));
    assert_eq!(patched.len(), 1, "{patched:#?}");
    assert!(
        patched[0].contains("must not carry [patch.crates-io]"),
        "{patched:#?}"
    );
}

#[test]
fn dev_dependency_follows_the_same_crates_io_version_form() {
    let testing =
        "\n[dev-dependencies]\nkxed = { version = \"0.0.1-alpha\", features = [\"testing\"] }\n";
    assert_eq!(
        check(&guide("kxed = \"0.0.1-alpha\"", testing)),
        Vec::<String>::new()
    );
    let pinned = "\n[dev-dependencies]\nkxed = { version = \"0.0.1-alpha\", path = \"../kxed\", features = [\"testing\"] }\n";
    assert_eq!(
        check(&guide("kxed = \"0.0.1-alpha\"", pinned)),
        vec![
            "the [dev-dependencies] kxed dependency must not set `path`; use crates.io version form"
        ]
    );
}

#[test]
fn crates_io_forms_rewrite_to_local_paths_with_root_patches() {
    let root = Path::new("/repo");
    let root_manifest = "[workspace]\nmembers = []\n\n[patch.crates-io]\nsqlx-core = { path = \"third_party/sqlx-core\" }\n";
    let plain = guide("kxed = \"0.0.1-alpha\"", "");
    let rewritten =
        manifest::rewrite(&plain, &root.join("crates/kxed"), root_manifest, root).unwrap();
    assert!(
        rewritten.contains("kxed = { path = \"/repo/crates/kxed\" }"),
        "{rewritten}"
    );

    let featured = guide(
        "kxed = { version = \"0.0.1-alpha\", features = [\"auth\"] }",
        "",
    );
    let rewritten =
        manifest::rewrite(&featured, &root.join("crates/kxed"), root_manifest, root).unwrap();
    assert!(
        rewritten.contains("kxed = { path = \"/repo/crates/kxed\", features = [\"auth\"] }"),
        "{rewritten}"
    );
    assert!(
        rewritten.contains("sqlx-core = { path = \"/repo/third_party/sqlx-core\" }"),
        "{rewritten}"
    );
}
