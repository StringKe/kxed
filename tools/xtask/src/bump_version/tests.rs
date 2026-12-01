use super::files::{apply_version_bump, promote_changelog};
use super::{parse_args, read_workspace_version, resolve_target_version, TargetVersion};
use crate::manifest_check::version::ReleaseStage;
use std::fs;

#[test]
fn parses_cli_flags_and_rejects_conflicting_targets() {
    let next = parse_args(&["--next-alpha".into(), "--dry-run".into()]).unwrap();
    assert_eq!(next.target, TargetVersion::NextAlpha);
    assert!(next.dry_run);
    assert!(next.sync_lock);

    let explicit = parse_args(&["0.0.2-alpha".into(), "--no-lock".into()]).unwrap();
    assert_eq!(
        explicit.target,
        TargetVersion::Explicit("0.0.2-alpha".into())
    );
    assert!(!explicit.dry_run);
    assert!(!explicit.sync_lock);

    assert!(parse_args(&[]).is_err());
    assert!(parse_args(&["--next-alpha".into(), "0.0.2-alpha".into()]).is_err());
    assert!(parse_args(&["--unknown".into()]).is_err());
}

#[test]
fn resolves_next_alpha_and_enforces_stage_gate() {
    let next = resolve_target_version(
        "0.0.1-alpha",
        &TargetVersion::NextAlpha,
        ReleaseStage::Alpha,
    )
    .unwrap();
    assert_eq!(next, "0.0.2-alpha");

    let next_ten = resolve_target_version(
        "0.0.9-alpha",
        &TargetVersion::NextAlpha,
        ReleaseStage::Alpha,
    )
    .unwrap();
    assert_eq!(next_ten, "0.0.10-alpha");

    assert!(resolve_target_version(
        "0.0.1-alpha",
        &TargetVersion::Explicit("0.0.2-beta".into()),
        ReleaseStage::Alpha
    )
    .is_err());
    assert!(resolve_target_version(
        "0.0.1-alpha",
        &TargetVersion::Explicit("0.0.2".into()),
        ReleaseStage::Alpha
    )
    .is_err());
    assert!(resolve_target_version(
        "0.0.1-alpha",
        &TargetVersion::Explicit("0.0.02-alpha".into()),
        ReleaseStage::Alpha
    )
    .is_err());
}

#[test]
fn promotes_changelog_and_preserves_historical_entries() {
    let raw = "# Changelog\n\n## [Unreleased]\n\n- 新增一键升版命令。\n\n## [0.0.1-alpha]\n\n首发说明。\n";
    let updated = promote_changelog(raw, "0.0.2-alpha").unwrap();
    assert!(updated.contains("## [Unreleased]\n\n暂无未发布变更。\n\n## [0.0.2-alpha]\n\n- 新增一键升版命令。\n\n## [0.0.1-alpha]\n\n首发说明。"));
    assert!(promote_changelog(&updated, "0.0.2-alpha").is_none());
}

#[test]
fn applies_version_bump_across_workspace_files_and_supports_dry_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    fs::create_dir_all(root.join("third_party/sea-orm-migration")).unwrap();
    fs::create_dir_all(root.join("tests/repo/fixtures/sample-consumer")).unwrap();
    fs::create_dir_all(root.join("crates/plugins")).unwrap();
    fs::create_dir_all(root.join("docs/guide")).unwrap();
    fs::create_dir_all(root.join("packages/game-framework-pixi")).unwrap();

    fs::write(
        root.join("Cargo.toml"),
        "[workspace.package]\nversion = \"0.0.1-alpha\"\n[workspace.dependencies]\nkxed = { version = \"0.0.1-alpha\", path = \"crates/kxed\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("third_party/sea-orm-migration/Cargo.toml"),
        "[package]\nversion = \"0.0.1-alpha\"\n[dependencies]\nkxed-sea-orm = { version = \"=0.0.1-alpha\" }\n",
    )
    .unwrap();
    fs::write(
        root.join("tests/repo/fixtures/sample-consumer/Cargo.toml"),
        "[dependencies]\nkxed = \"=0.0.1-alpha\"\n",
    )
    .unwrap();
    fs::write(
        root.join("crates/plugins/README.md"),
        "kxed = \"0.0.1-alpha\"\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/guide/01-start.md"),
        "cargo add kxed@0.0.1-alpha\n",
    )
    .unwrap();
    fs::write(
        root.join("docs/RELEASING.md"),
        "cargo add kxed@0.0.1-alpha\nkxed = \"0.0.1-alpha\"\n首发 `0.0.1-alpha`，日常迭代递增为 `0.0.2-alpha`\n",
    )
    .unwrap();
    fs::write(
        root.join("CHANGELOG.md"),
        "# Changelog\n\n## [Unreleased]\n\n暂无未发布变更。\n\n## [0.0.1-alpha]\n\n首发。\n",
    )
    .unwrap();
    fs::write(
        root.join("packages/game-framework-pixi/package.json"),
        "{\"version\":\"0.0.1-alpha\",\"peerDependencies\":{\"@stringke/game-framework-core\":\"^0.0.1-alpha\"}}\n",
    )
    .unwrap();

    assert_eq!(read_workspace_version(root).unwrap(), "0.0.1-alpha");

    let preview = apply_version_bump(root, "0.0.1-alpha", "0.0.2-alpha", true).unwrap();
    assert_eq!(preview.updated_files.len(), 8);
    assert!(preview.changelog_updated);
    assert_eq!(read_workspace_version(root).unwrap(), "0.0.1-alpha");

    let applied = apply_version_bump(root, "0.0.1-alpha", "0.0.2-alpha", false).unwrap();
    assert_eq!(applied.updated_files.len(), 8);
    assert_eq!(read_workspace_version(root).unwrap(), "0.0.2-alpha");
    let pixi_pkg =
        fs::read_to_string(root.join("packages/game-framework-pixi/package.json")).unwrap();
    assert!(pixi_pkg.contains("\"version\":\"0.0.2-alpha\""));
    assert!(pixi_pkg.contains("\"^0.0.2-alpha\""));
    let releasing = fs::read_to_string(root.join("docs/RELEASING.md")).unwrap();
    assert!(releasing.contains("kxed@0.0.2-alpha"));
    assert!(releasing.contains("kxed = \"0.0.2-alpha\""));
    assert!(releasing.contains("首发 `0.0.1-alpha`"));
    assert!(
        fs::read_to_string(root.join("third_party/sea-orm-migration/Cargo.toml"))
            .unwrap()
            .contains("=0.0.2-alpha")
    );
    assert!(
        fs::read_to_string(root.join("tests/repo/fixtures/sample-consumer/Cargo.toml"))
            .unwrap()
            .contains("=0.0.2-alpha")
    );
    let changelog = fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
    assert!(changelog.contains("## [0.0.2-alpha]"));
    assert!(changelog.contains("## [0.0.1-alpha]"));
}
