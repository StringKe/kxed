use super::files::{apply_version_bump, promote_changelog};
use super::{TargetVersion, parse_args, read_workspace_version, resolve_target_version};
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

    assert!(
        resolve_target_version(
            "0.0.1-alpha",
            &TargetVersion::Explicit("0.0.2-beta".into()),
            ReleaseStage::Alpha
        )
        .is_err()
    );
    assert!(
        resolve_target_version(
            "0.0.1-alpha",
            &TargetVersion::Explicit("0.0.2".into()),
            ReleaseStage::Alpha
        )
        .is_err()
    );
    assert!(
        resolve_target_version(
            "0.0.1-alpha",
            &TargetVersion::Explicit("0.0.02-alpha".into()),
            ReleaseStage::Alpha
        )
        .is_err()
    );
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

    for (path, content) in [
        (
            "Cargo.toml",
            "[workspace.package]\nversion = \"0.0.1-alpha\"\n[workspace.dependencies]\nkxed = { version = \"0.0.1-alpha\", path = \"crates/kxed\" }\n",
        ),
        (
            "third_party/sea-orm-migration/Cargo.toml",
            "[package]\nversion = \"0.0.1-alpha\"\n[dependencies]\nkxed-sea-orm = { version = \"=0.0.1-alpha\" }\n",
        ),
        (
            "tests/repo/fixtures/sample-consumer/Cargo.toml",
            "[dependencies]\nkxed = \"=0.0.1-alpha\"\n",
        ),
        ("crates/plugins/README.md", "kxed = \"0.0.1-alpha\"\n"),
        ("docs/guide/01-start.md", "cargo add kxed@0.0.1-alpha\n"),
        (
            "docs/maintainers/RELEASING.md",
            "cargo add kxed@0.0.1-alpha\nkxed = \"0.0.1-alpha\"\n首发 `0.0.1-alpha`，日常迭代递增为 `0.0.2-alpha`\n",
        ),
        (
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n暂无未发布变更。\n\n## [0.0.1-alpha]\n\n首发。\n",
        ),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    assert_eq!(read_workspace_version(root).unwrap(), "0.0.1-alpha");

    let preview = apply_version_bump(root, "0.0.1-alpha", "0.0.2-alpha", true).unwrap();
    assert_eq!(preview.updated_files.len(), 7);
    assert!(preview.changelog_updated);
    assert_eq!(read_workspace_version(root).unwrap(), "0.0.1-alpha");

    let applied = apply_version_bump(root, "0.0.1-alpha", "0.0.2-alpha", false).unwrap();
    assert_eq!(applied.updated_files.len(), 7);
    assert_eq!(read_workspace_version(root).unwrap(), "0.0.2-alpha");
    let releasing = fs::read_to_string(root.join("docs/maintainers/RELEASING.md")).unwrap();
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

#[test]
fn vite_revision_bumps_only_the_stale_copies_and_is_idempotent() {
    let files = [
        "crates/plugins/assets/vite-plugin/src/options.ts",
        "crates/plugins/assets/vite-plugin/dist/kxed-vite.ts",
        "crates/plugins/tests/generated/kxed-vite.ts",
        "examples/web-spa/web/kxed-vite.ts",
    ];
    let (from, to) = ("0.0.5-alpha", "0.0.6-alpha");
    let source = |revision| format!("export const KXED_PLUGIN_REV = '{revision}'\n");
    for mask in 0..1 << files.len() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut stale = Vec::new();
        for (index, name) in files.iter().enumerate() {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let outdated = mask & 1 << index != 0;
            if outdated {
                stale.push(*name);
            }
            fs::write(path, source(if outdated { from } else { to })).unwrap();
        }
        stale.sort_unstable();
        for dry_run in [true, false] {
            let report = apply_version_bump(root, from, to, dry_run).unwrap();
            assert_eq!(report.updated_files, stale, "{mask:b}, dry_run={dry_run}");
            for name in files {
                let expected = if dry_run && stale.contains(&name) {
                    from
                } else {
                    to
                };
                assert_eq!(
                    fs::read_to_string(root.join(name)).unwrap(),
                    source(expected),
                    "{name}"
                );
            }
        }
        assert!(
            apply_version_bump(root, from, to, false)
                .unwrap()
                .updated_files
                .is_empty()
        );
    }
}
