use super::patch_markers::{check, manifest_of, references, README};
use super::{patch_retirement, patches, Tracked};
use crate::readme_consumer::PATCH_MARKER;
use std::collections::BTreeMap;

fn users(names: &[(&str, &str)]) -> BTreeMap<String, String> {
    names
        .iter()
        .map(|(name, path)| ((*name).to_owned(), (*path).to_owned()))
        .collect()
}

const LISTED: &str = "# third_party\n\n引用编译期标记的 crate：sqlx-core 由 `kxed-task` 的 SQL 存储与 `kxed-plugin-auth` 引用。`cargo xtask readme-consumer --patch-guard` 证明开 `task-postgres` 时编译失败。\n";

#[test]
fn the_listed_crates_match_the_crates_whose_sources_reference_the_marker() {
    let found = users(&[
        ("kxed-task", "capabilities/task/src/storage/sql/mod.rs"),
        ("kxed-plugin-auth", "plugins/auth/src/lib.rs"),
    ]);
    assert!(
        check(LISTED, &found).is_empty(),
        "{:?}",
        check(LISTED, &found)
    );
}

#[test]
fn a_missing_or_stale_entry_is_reported_with_the_referencing_file() {
    let found = users(&[
        ("kxed-task", "capabilities/task/src/storage/sql/mod.rs"),
        ("kxed-plugin-session", "plugins/session/src/lib.rs"),
    ]);
    let failures = check(LISTED, &found);
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("`kxed-plugin-session`")
            && failures[0].contains("plugins/session/src/lib.rs"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("lists `kxed-plugin-auth`"),
        "{failures:?}"
    );
    assert_eq!(
        check("# third_party\n", &found),
        [format!(
            "{README} has no paragraph starting with 引用编译期标记的 crate："
        )]
    );
}

#[test]
fn only_a_path_reference_outside_comments_counts_and_the_nearest_manifest_owns_it() {
    assert!(references(&format!(
        "#[cfg(feature = \"postgres\")]\nconst _: () = sqlx_core::{PATCH_MARKER}; // why\n"
    )));
    assert!(!references(&format!("// sqlx_core::{PATCH_MARKER}\n")));
    assert!(!references(&format!(
        "const NAME: &str = \"{PATCH_MARKER}\";\n"
    )));
    let tracked = Tracked::new(
        [
            "Cargo.toml",
            "plugins/seaorm/Cargo.toml",
            "plugins/seaorm/src/lib.rs",
            "plugins/seaorm/macros/Cargo.toml",
        ]
        .map(String::from),
    );
    assert_eq!(
        manifest_of("plugins/seaorm/src/lib.rs", &tracked).as_deref(),
        Some("plugins/seaorm/Cargo.toml")
    );
    assert_eq!(
        manifest_of("plugins/seaorm/macros/src/lib.rs", &tracked).as_deref(),
        Some("plugins/seaorm/macros/Cargo.toml")
    );
}

fn documents() -> Vec<(String, String)> {
    let guide = format!("# Guide\n\nPostgreSQL 要加补丁表。\n\n```toml\n[patch.crates-io]\n```\n\n漏抄时报 `{PATCH_MARKER}`。\n");
    let english = "Copy the Patch table from the README.\n".to_owned();
    vec![
        ("docs/guide/01-start.md".to_owned(), guide),
        ("docs/en/README.md".to_owned(), english),
    ]
}

#[test]
fn live_patches_and_markers_may_be_mentioned_anywhere() {
    assert_eq!(
        patch_retirement::check(true, true, &[], &documents()),
        Vec::<String>::new()
    );
}

#[test]
fn a_removed_renamed_copy_is_reported_at_every_mention() {
    let documents = vec![
        (
            "docs/RELEASING.md".to_owned(),
            "| 0 | `kxed-fred`（在 `third_party/fred` 目录发布） |\n上游 fred 10.2 已修复。\n"
                .to_owned(),
        ),
        (
            "crates/fabric/README.md".to_owned(),
            "`kxed-chitchat` 是 path 依赖。\n".to_owned(),
        ),
    ];
    assert_eq!(
        patch_retirement::check(true, true, &[], &documents),
        Vec::<String>::new()
    );
    let found = patch_retirement::check(true, true, &["fred"], &documents);
    let mentions: Vec<&str> = found
        .iter()
        .map(|failure| failure.split(" but ").next().unwrap())
        .collect();
    assert_eq!(
        mentions,
        [
            "docs/RELEASING.md:1: mentions `kxed-fred`",
            "docs/RELEASING.md:1: mentions `third_party/fred`"
        ],
        "{found:#?}"
    );
}

#[test]
fn a_retired_patch_table_or_marker_is_reported_at_every_mention() {
    let table = patch_retirement::check(false, true, &[], &documents());
    let lines: Vec<&str> = table
        .iter()
        .map(|failure| failure.split(": mentions").next().unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            "docs/guide/01-start.md:3",
            "docs/guide/01-start.md:6",
            "docs/en/README.md:1"
        ],
        "{table:#?}"
    );
    let marker = patch_retirement::check(true, false, &[], &documents());
    assert_eq!(marker.len(), 1, "{marker:#?}");
    assert!(
        marker[0].starts_with(&format!(
            "docs/guide/01-start.md:9: mentions `{PATCH_MARKER}`"
        )),
        "{marker:#?}"
    );
}

#[test]
fn the_scan_follows_the_code_and_leaves_history_and_upstream_copies_alone() {
    let mention = "照抄 README 的补丁表 `[patch.crates-io]`。\n";
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = []\n"),
        (
            "README.md",
            "# kxed\n\n## 依赖补丁\n\n```toml\n[patch.crates-io]\n```\n",
        ),
        ("CHANGELOG.md", mention),
        ("docs/UPGRADING.md", mention),
        ("docs/verification/2026-10-01-run.md", mention),
        ("third_party/README.md", mention),
        ("docs/guide/01-start.md", "# Guide\n\n不需要额外配置。\n"),
    ];
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let tracked = Tracked::new(files.map(|(path, _)| path.to_owned()));
    let found = patch_retirement::run(directory.path(), &tracked).unwrap();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].starts_with("README.md:6: mentions `[patch.crates-io]`"),
        "{found:#?}"
    );
    assert_eq!(patches::check(files[0].1, files[1].1), Vec::<String>::new());
}
