use super::patch_markers::{check, manifest_of, references, README};
use super::Tracked;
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
