use super::{dependency, manifest};
use std::path::Path;

const README: &str = "[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n\n[patch.crates-io]\nchitchat = { git = \"https://github.com/StringKe/kxed.git\" }\nfred = { git = \"https://github.com/StringKe/kxed.git\" }\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n";
const PATCHES: &str = "\n[patch.crates-io]\nchitchat = { git = \"https://github.com/StringKe/kxed.git\" }\nfred = { git = \"https://github.com/StringKe/kxed.git\" }\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n";

fn guide(kxed: &str, patches: &str) -> String {
    format!("[package]\nname = \"demo\"\nedition = \"2021\"\n\n[dependencies]\n{kxed}\nserde = \"1\"\n{patches}")
}

#[test]
fn a_git_dependency_with_features_and_the_readme_patch_table_passes() {
    let plain = guide(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\" }",
        PATCHES,
    );
    assert_eq!(dependency::check(&plain, README), Vec::<String>::new());
    let featured = guide("kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"seaorm-sqlite\", \"search\"] }", PATCHES);
    assert_eq!(dependency::check(&featured, README), Vec::<String>::new());
}

#[test]
fn a_crates_io_version_fails_because_kxed_is_not_published() {
    let found = dependency::check(&guide("kxed = \"0.1\"", PATCHES), README);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].contains("must be the git dependency"),
        "{found:#?}"
    );
    let versioned = dependency::check(
        &guide(
            "kxed = { version = \"0.1\", features = [\"livecell-fly\"] }",
            PATCHES,
        ),
        README,
    );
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
    let fork = dependency::check(
        &guide(
            "kxed = { git = \"https://github.com/someone/kxed.git\" }",
            PATCHES,
        ),
        README,
    );
    assert!(
        fork.iter()
            .any(|line| line.contains("must be a git dependency")),
        "{fork:#?}"
    );
    let pinned = dependency::check(
        &guide(
            "kxed = { git = \"https://github.com/StringKe/kxed.git\", rev = \"abc\" }",
            PATCHES,
        ),
        README,
    );
    assert_eq!(
        pinned,
        vec!["the kxed dependency must not set `rev`; copy the README quick start form"]
    );
}

#[test]
fn the_patch_table_must_list_the_same_three_entries_as_the_readme() {
    let kxed = "kxed = { git = \"https://github.com/StringKe/kxed.git\" }";
    let missing = dependency::check(&guide(kxed, ""), README);
    assert_eq!(missing.len(), 1, "{missing:#?}");
    assert!(
        missing[0].contains("has no [patch.crates-io]"),
        "{missing:#?}"
    );
    let short = PATCHES.replace(
        "chitchat = { git = \"https://github.com/StringKe/kxed.git\" }\n",
        "",
    );
    let found = dependency::check(&guide(kxed, &short), README);
    assert!(
        found
            .iter()
            .any(|line| line.contains("must equal the README quick start table")),
        "{found:#?}"
    );
    let local = PATCHES.replace(
        "fred = { git = \"https://github.com/StringKe/kxed.git\" }",
        "fred = { path = \"../fred\" }",
    );
    assert_eq!(dependency::check(&guide(kxed, &local), README).len(), 1);
}

#[test]
fn the_git_form_is_rewritten_to_local_paths_with_the_root_patches() {
    let root = Path::new("/repo");
    let root_manifest =
        "[workspace]\nmembers = []\n\n[patch.crates-io]\nfred = { path = \"third_party/fred\" }\n";
    let source = guide(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"auth\"] }",
        PATCHES,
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
        rewritten.contains("fred = { path = \"/repo/third_party/fred\" }"),
        "{rewritten}"
    );
    assert!(rewritten.contains("serde = \"1\""), "{rewritten}");
}
