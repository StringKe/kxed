use super::{dependency, manifest};
use std::path::Path;

const README: &str = "[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n";
const PATCHES: &str =
    "\n[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n";
const KXED: &str = "kxed = { git = \"https://github.com/StringKe/kxed.git\" }";
const KXED_POSTGRES: &str = "kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"auth\", \"auth-postgres\"] }";

fn guide(kxed: &str, patches: &str) -> String {
    format!("[package]\nname = \"demo\"\nedition = \"2021\"\n\n[dependencies]\n{kxed}\nserde = \"1\"\n{patches}")
}

fn check(manifest: &str) -> Vec<String> {
    dependency::check_against(manifest, README, PATCHES)
}

#[test]
fn a_git_dependency_without_network_sql_features_passes_without_a_patch_table() {
    assert_eq!(check(&guide(KXED, "")), Vec::<String>::new());
    let featured = guide("kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"seaorm-sqlite\", \"search\"] }", "");
    assert_eq!(check(&featured), Vec::<String>::new());
}

#[test]
fn a_crates_io_version_fails_because_kxed_is_not_published() {
    let found = check(&guide("kxed = \"0.1\"", ""));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].contains("must be the git dependency"),
        "{found:#?}"
    );
    let versioned = check(&guide(
        "kxed = { version = \"0.1\", features = [\"livecell-fly\"] }",
        "",
    ));
    assert!(
        versioned
            .iter()
            .any(|line| line.contains("must be a git dependency")),
        "{versioned:#?}"
    );
    assert!(
        versioned
            .iter()
            .any(|line| line.contains("must not set `version`")),
        "{versioned:#?}"
    );
}

#[test]
fn another_repository_or_a_pinned_rev_fails() {
    let fork = check(&guide(
        "kxed = { git = \"https://github.com/someone/kxed.git\" }",
        "",
    ));
    assert!(
        fork.iter()
            .any(|line| line.contains("must be a git dependency")),
        "{fork:#?}"
    );
    let pinned = check(&guide(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\", rev = \"abc\" }",
        "",
    ));
    assert_eq!(
        pinned,
        vec!["the kxed dependency must not set `rev`; copy the README quick start form"]
    );
}

#[test]
fn a_testing_dev_dependency_follows_the_same_git_form() {
    let testing = "\n[dev-dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"testing\"] }\n";
    assert_eq!(check(&guide(KXED, testing)), Vec::<String>::new());
    let pinned = "\n[dev-dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\", branch = \"main\", features = [\"testing\"] }\n";
    assert_eq!(
        check(&guide(KXED, pinned)),
        vec!["the [dev-dependencies] kxed dependency must not set `branch`; copy the README quick start form"]
    );
}

#[test]
fn a_network_sql_feature_requires_exactly_the_readme_patch_table() {
    assert_eq!(check(&guide(KXED_POSTGRES, PATCHES)), Vec::<String>::new());
    let missing = check(&guide(KXED_POSTGRES, ""));
    assert_eq!(missing.len(), 1, "{missing:#?}");
    assert!(
        missing[0].contains("enables auth-postgres and needs [patch.crates-io]"),
        "{missing:#?}"
    );
    let stale = format!("{PATCHES}fred = {{ git = \"https://github.com/StringKe/kxed.git\" }}\n");
    let found = check(&guide(KXED_POSTGRES, &stale));
    assert!(
        found
            .iter()
            .any(|line| line.contains("must equal the README 依赖补丁 table")),
        "{found:#?}"
    );
    let local = PATCHES.replace(
        "sqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }",
        "sqlx-core = { path = \"../sqlx-core\" }",
    );
    assert_eq!(check(&guide(KXED_POSTGRES, &local)).len(), 1);
}

#[test]
fn a_patch_table_without_a_network_sql_feature_fails() {
    let found = check(&guide(KXED, PATCHES));
    assert_eq!(
        found,
        vec!["the guide enables no network SQL feature and must not carry [patch.crates-io]"]
    );
}

#[test]
fn the_git_form_is_rewritten_to_local_paths_with_the_root_patches() {
    let root = Path::new("/repo");
    let root_manifest = "[workspace]\nmembers = []\n\n[patch.crates-io]\nsqlx-core = { path = \"third_party/sqlx-core\" }\n";
    let source = guide(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"auth\"] }",
        "",
    );
    let rewritten =
        manifest::rewrite(&source, &root.join("crates/kxed"), root_manifest, root).unwrap();
    assert!(
        rewritten.contains("kxed = { path = \"/repo/crates/kxed\", features = [\"auth\"] }"),
        "{rewritten}"
    );
    assert!(!rewritten.contains("github.com"), "{rewritten}");
    assert_eq!(
        rewritten.matches("[patch.crates-io]").count(),
        1,
        "{rewritten}"
    );
    assert!(
        rewritten.contains("sqlx-core = { path = \"/repo/third_party/sqlx-core\" }"),
        "{rewritten}"
    );
    assert!(rewritten.contains("serde = \"1\""), "{rewritten}");
    let patched = guide(KXED_POSTGRES, PATCHES);
    let rewritten =
        manifest::rewrite(&patched, &root.join("crates/kxed"), root_manifest, root).unwrap();
    assert_eq!(
        rewritten.matches("[patch.crates-io]").count(),
        1,
        "{rewritten}"
    );
}
