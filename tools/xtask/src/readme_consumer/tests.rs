use super::{parse, quick_start, validate_quick_start, with_edition};

const README: &str = "# kxed\n\n## 快速开始\n\n```toml\n[package]\nname = \"demo\"\nversion = \"0.0.1-alpha\"\nedition = \"2021\"\n\n[dependencies]\nkxed = \"0.0.1-alpha\"\n```\n\n```rust\nfn main() {}\n```\n\n## 文档\n\n```toml\nignored = true\n```\n";

#[test]
fn quick_start_extracts_crates_io_manifest_and_main_source() {
    let (manifest, main) = quick_start(README).unwrap();
    assert_eq!(main, "fn main() {}\n");
    validate_quick_start(&manifest, "0.0.1-alpha").unwrap();
    assert!(!manifest.contains("ignored"), "{manifest}");
}

#[test]
fn quick_start_rejects_git_dependencies_patch_tables_or_mismatched_versions() {
    assert!(
        validate_quick_start(
            "[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n",
            "0.0.1-alpha"
        )
        .is_err()
    );
    assert!(validate_quick_start(
        "[dependencies]\nkxed = \"0.0.1-alpha\"\n[patch.crates-io]\nsqlx-core = { path = \"x\" }\n",
        "0.0.1-alpha"
    )
    .is_err());
    assert!(
        validate_quick_start("[dependencies]\nkxed = \"0.0.2-alpha\"\n", "0.0.1-alpha").is_err()
    );
}

#[test]
fn edition_and_cli_options_parse_cleanly() {
    let manifest = "[package]\nname = \"demo\"\nedition = \"2021\"\n\n[dependencies]\n";
    let rewritten = with_edition(manifest, "2024").unwrap();
    assert!(rewritten.contains("edition = \"2024\"\n"), "{rewritten}");
    let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let options = parse(&args(&["--out", "o", "--crates-io", "--edition", "2024"])).unwrap();
    assert_eq!(options.out, "o");
    assert!(options.crates_io);
    assert_eq!(options.edition.as_deref(), Some("2024"));
    assert!(parse(&args(&["--crates-io"])).is_err());
    assert!(parse(&args(&["--out", "o", "--patch-guard"])).is_err());
}
