use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const STATIC_TARGETS: &[&str] = &[
    "Cargo.toml",
    "desktop/Cargo.toml",
    "third_party/chitchat/Cargo.toml",
    "third_party/fred/Cargo.toml",
    "third_party/sea-orm/Cargo.toml",
    "third_party/sea-orm-migration/Cargo.toml",
    "crates/plugins/assets/rpc-ts/client/package.json",
    "crates/plugins/assets/rpc-ts/client/package-lock.json",
    "crates/plugins/assets/vite-plugin/package.json",
    "crates/plugins/assets/vite-plugin/package-lock.json",
    "crates/plugins/assets/vite-plugin/src/options.ts",
    "crates/plugins/assets/vite-plugin/dist/kxed-vite.ts",
    "crates/plugins/tests/generated/kxed-vite.ts",
    "examples/web-spa/web/kxed-vite.ts",
    "crates/livecell/package.json",
    "crates/livecell/package-lock.json",
    "packages/game-framework-core/package.json",
    "packages/game-framework-core/package-lock.json",
    "packages/game-framework-pixi/package.json",
    "packages/game-framework-pixi/package-lock.json",
    "packages/game-framework-web/package.json",
    "packages/game-framework-web/package-lock.json",
    "README.md",
    "SECURITY.md",
    "desktop/README.md",
    "third_party/README.md",
    "docs/LAYOUT.md",
    "docs/SPEC.md",
    "docs/PROCEDURE.md",
    "docs/guide/README.md",
    "crates/core/docs/PLUGIN.md",
    "crates/runtime/docs/REDIS.md",
    "crates/livecell/docs/LIVECELL-COMPONENT.md",
    "crates/livecell/docs/FLY-GUIDE.md",
    "deploy/observability/prometheus-service.test.yaml",
];

const README_SCAN_ROOTS: &[&str] = &["crates"];
const CRATE_DOC_DIRS: &[&str] = &[
    "crates/runtime/docs",
    "crates/livecell/docs",
    "crates/plugins/docs",
];
const EMPTY_UNRELEASED_NOTE: &str = "暂无未发布变更。";

#[derive(Debug, Default)]
pub struct BumpReport {
    pub updated_files: Vec<String>,
    pub changelog_updated: bool,
}

pub fn apply_version_bump(
    root: &Path,
    current: &str,
    target: &str,
    dry_run: bool,
) -> Result<BumpReport> {
    let mut report = BumpReport::default();
    for relative in collect_target_files(root)? {
        let full = root.join(&relative);
        let original =
            fs::read_to_string(&full).with_context(|| format!("reading {}", full.display()))?;
        if !original.contains(current) {
            continue;
        }
        let updated = original.replace(current, target);
        if updated != original {
            if !dry_run {
                fs::write(&full, updated).with_context(|| format!("writing {}", full.display()))?;
            }
            report.updated_files.push(relative);
        }
    }

    let releasing_path = root.join("docs/RELEASING.md");
    if releasing_path.is_file() {
        let original = fs::read_to_string(&releasing_path)
            .with_context(|| format!("reading {}", releasing_path.display()))?;
        let updated = original
            .replace(&format!("kxed@{current}"), &format!("kxed@{target}"))
            .replace(
                &format!("kxed = \"{current}\""),
                &format!("kxed = \"{target}\""),
            );
        if updated != original {
            if !dry_run {
                fs::write(&releasing_path, updated)
                    .with_context(|| format!("writing {}", releasing_path.display()))?;
            }
            report.updated_files.push("docs/RELEASING.md".to_owned());
        }
    }

    let changelog_path = root.join("CHANGELOG.md");
    if changelog_path.is_file() {
        let original = fs::read_to_string(&changelog_path)
            .with_context(|| format!("reading {}", changelog_path.display()))?;
        if let Some(updated) = promote_changelog(&original, target) {
            if !dry_run {
                fs::write(&changelog_path, updated)
                    .with_context(|| format!("writing {}", changelog_path.display()))?;
            }
            report.changelog_updated = true;
            report.updated_files.push("CHANGELOG.md".to_owned());
        }
    }

    Ok(report)
}

fn collect_target_files(root: &Path) -> Result<Vec<String>> {
    let mut paths = BTreeSet::new();
    for relative in STATIC_TARGETS {
        if root.join(relative).is_file() {
            paths.insert((*relative).to_owned());
        }
    }

    let fixtures_dir = root.join("tests/repo/fixtures");
    if fixtures_dir.is_dir() {
        for entry in fs::read_dir(&fixtures_dir)? {
            let entry = entry?;
            let manifest = entry.path().join("Cargo.toml");
            if manifest.is_file() {
                paths.insert(to_relative(root, &manifest));
            }
        }
    }

    let guide_dir = root.join("docs/guide");
    if guide_dir.is_dir() {
        for entry in fs::read_dir(&guide_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("md") {
                paths.insert(to_relative(root, &path));
            }
        }
    }

    for doc_dir in CRATE_DOC_DIRS {
        let dir = root.join(doc_dir);
        if dir.is_dir() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("md") {
                    paths.insert(to_relative(root, &path));
                }
            }
        }
    }

    for scan_root in README_SCAN_ROOTS {
        let base = root.join(scan_root);
        if base.is_dir() {
            collect_readmes(root, &base, &mut paths)?;
        }
    }

    Ok(paths.into_iter().collect())
}

fn collect_readmes(root: &Path, dir: &Path, out: &mut BTreeSet<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            if name == "target" || name == "node_modules" {
                continue;
            }
            collect_readmes(root, &path, out)?;
        } else if entry.file_name() == "README.md" {
            out.insert(to_relative(root, &path));
        }
    }
    Ok(())
}

fn to_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 将 `## [Unreleased]` 下的未发布条目归档进新建的 `## [<target>]` 小节，完整保留历史版本记录。
pub(crate) fn promote_changelog(original: &str, target: &str) -> Option<String> {
    let target_heading = format!("## [{target}]");
    if original.contains(&target_heading) {
        return None;
    }
    let unreleased_heading = "## [Unreleased]";
    let start = original.find(unreleased_heading)?;
    let after_heading = start + unreleased_heading.len();
    let rest = &original[after_heading..];

    let next_section_offset = rest.find("\n## [").map(|idx| idx + 1);
    let (body_raw, tail) = match next_section_offset {
        Some(offset) => (&rest[..offset], &rest[offset..]),
        None => (rest, ""),
    };

    let trimmed = body_raw.trim();
    let promoted_body = if trimmed.is_empty() || trimmed == EMPTY_UNRELEASED_NOTE {
        format!("本次 `{target}` 预发布版本更新内容待补充。")
    } else {
        trimmed.to_owned()
    };

    let mut out = String::with_capacity(original.len() + target.len() + 64);
    out.push_str(&original[..after_heading]);
    out.push_str("\n\n");
    out.push_str(EMPTY_UNRELEASED_NOTE);
    out.push_str("\n\n");
    out.push_str(&target_heading);
    out.push_str("\n\n");
    out.push_str(&promoted_body);
    out.push_str("\n\n");
    out.push_str(tail.trim_start_matches('\n'));
    Some(out)
}
