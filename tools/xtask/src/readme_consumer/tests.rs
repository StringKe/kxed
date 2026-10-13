use super::verify::unpublished_reason;
use super::{
    check_command, parse, patch_fence, pin, quick_start, with_edition, with_feature,
    NETWORK_SQL_FEATURES,
};
use crate::support::env_of;

#[test]
fn the_consumer_checks_without_incremental_inside_its_own_directory() {
    let command = check_command(std::path::Path::new("/out"));
    assert_eq!(env_of(&command, "CARGO_INCREMENTAL"), Some("0".as_ref()));
    assert_eq!(
        env_of(&command, "CARGO_TARGET_DIR"),
        Some("/out/target".as_ref())
    );
}

const README: &str = "# kxed\n\n## 快速开始\n\n```toml\n[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n\n```rust\nfn main() {}\n```\n\n```bash\ncargo run\n```\n\n## 依赖补丁\n\n```toml\n[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n\n## 文档\n\n```toml\nignored = true\n```\n";

#[test]
fn the_quick_start_blocks_become_the_manifest_and_main_with_every_entry_pinned() {
    let (manifest, main) = quick_start(README).unwrap();
    assert_eq!(main, "fn main() {}\n");
    assert!(!manifest.contains("[patch.crates-io]"), "{manifest}");
    let pinned = pin(&manifest, "abc123").unwrap();
    assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 1, "{pinned}");
    assert!(!pinned.contains("ignored"), "{pinned}");
}

#[test]
fn the_patch_guard_adds_a_network_sql_feature_and_then_the_patch_section_table() {
    let (manifest, _) = quick_start(README).unwrap();
    let guarded = with_feature(&manifest, NETWORK_SQL_FEATURES[0]).unwrap();
    assert!(guarded.contains("kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"task-postgres\"] }"), "{guarded}");
    let featured = "[dependencies]\nkxed = { git = \"x\", features = [\"auth\"] }\n";
    assert!(with_feature(featured, "task-postgres")
        .unwrap()
        .contains("features = [\"task-postgres\", \"auth\"] }"));
    assert!(with_feature("[dependencies]\nserde = \"1\"\n", "task-postgres").is_err());
    let fence = patch_fence(README).unwrap();
    assert_eq!(
        fence,
        "[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n"
    );
    let pinned = pin(&format!("{}\n{fence}", guarded.trim_end()), "abc123").unwrap();
    assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 2, "{pinned}");
    assert!(patch_fence("## 依赖补丁\n\n```toml\na = 1\n```\n").is_err());
}

#[test]
fn the_edition_option_rewrites_the_single_edition_line_and_rejects_other_shapes() {
    let manifest = "[package]\nname = \"demo\"\nedition = \"2021\"\n\n[dependencies]\n";
    let rewritten = with_edition(manifest, "2024").unwrap();
    assert!(rewritten.contains("edition = \"2024\"\n"), "{rewritten}");
    assert!(!rewritten.contains("2021"), "{rewritten}");
    assert!(with_edition("[package]\nname = \"demo\"\n", "2024").is_err());
    let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let options = parse(&args(&["--rev", "abc", "--out", "o", "--edition", "2024"])).unwrap();
    assert_eq!(
        (options.rev.as_str(), options.edition.as_deref()),
        ("abc", Some("2024"))
    );
    assert!(!options.patch_guard);
    assert!(
        parse(&args(&["--rev", "abc", "--patch-guard", "--out", "o"]))
            .unwrap()
            .patch_guard
    );
    assert!(parse(&args(&["--rev", "abc"])).is_err());
    assert!(parse(&args(&["--rev", "abc", "--out", "o", "--unknown"])).is_err());
}

#[test]
fn a_readme_without_the_blocks_or_the_repository_dependency_is_rejected() {
    assert!(quick_start("## 快速开始\n\n```toml\na = 1\n```\n").is_err());
    assert!(pin("[dependencies]\nserde = \"1\"\n", "abc").is_err());
    assert!(pin(
        "kxed = { git = \"https://github.com/StringKe/kxed.git\", rev = \"x\" }\n",
        "abc"
    )
    .is_err());
}

#[test]
fn a_commit_on_no_remote_branch_is_unknown_rather_than_a_build_failure() {
    let reason = unpublished_reason("abc123", "").unwrap();
    assert!(
        reason.contains("abc123 is on no branch of origin"),
        "{reason}"
    );
    assert!(unpublished_reason("abc123", "  origin/main\n").is_none());
}
