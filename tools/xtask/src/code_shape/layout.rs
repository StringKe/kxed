//! `docs/maintainers/LAYOUT.md` 的模块布局：有子模块的职责用 `<module>/mod.rs`，`#[path]` 只指回共享文件，不给模块改名。

use std::collections::BTreeSet;
use std::path::Path;

const FIXTURES: &str = "tests/repo/fixtures/";
const ALWAYS_ROOTS: &[&str] = &["lib.rs", "main.rs", "build.rs"];
const TARGET_DIRS: &[&str] = &["tests", "benches", "examples"];

/// `names` 是相对仓库根、以 `/` 分隔的已跟踪路径；`X.rs` 与含 `.rs` 的 `X/` 并存时失败。
pub fn paired_failures(names: &[String]) -> Vec<String> {
    let all: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut directories = BTreeSet::new();
    for name in names.iter().filter(|name| name.ends_with(".rs")) {
        let mut rest = name.as_str();
        while let Some((parent, _)) = rest.rsplit_once('/') {
            directories.insert(parent);
            rest = parent;
        }
    }
    names
        .iter()
        .filter(|name| name.ends_with(".rs") && !name.starts_with(FIXTURES))
        .filter(|name| !crate_root(name, &all))
        .filter_map(|name| {
            let module = &name[..name.len() - ".rs".len()];
            directories.contains(module).then(|| {
                format!("{name}:1: module has submodules in {module}/; move it to {module}/mod.rs")
            })
        })
        .collect()
}

/// cargo 自动发现的 target 入口不能改成 `mod.rs`：包目录下 `tests/`、`benches/`、`examples/` 的直接文件与 `src/bin/` 的文件。
fn crate_root(name: &str, all: &BTreeSet<&str>) -> bool {
    let segments: Vec<&str> = name.split('/').collect();
    let file = segments[segments.len() - 1];
    if ALWAYS_ROOTS.contains(&file) {
        return true;
    }
    let package = |depth: usize| {
        let prefix = segments[..segments.len().saturating_sub(depth)].join("/");
        let manifest = match prefix.is_empty() {
            true => "Cargo.toml".to_owned(),
            false => format!("{prefix}/Cargo.toml"),
        };
        all.contains(manifest.as_str())
    };
    let parent = segments.len().checked_sub(2).map(|index| segments[index]);
    let grandparent = segments.len().checked_sub(3).map(|index| segments[index]);
    match (grandparent, parent) {
        (Some("src"), Some("bin")) => package(3),
        (_, Some(dir)) if TARGET_DIRS.contains(&dir) => package(2),
        _ => false,
    }
}

/// `#[path = "X"]` 之后声明的模块名必须等于 X 的文件名，X 是 `mod.rs` 时取其目录名。
pub fn renamed_path_modules(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") || path.starts_with(FIXTURES)
    {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some((target, rest)) = path_attribute(line) else {
            continue;
        };
        let declared = std::iter::once(rest)
            .chain(lines[index + 1..].iter().map(|line| line.trim()))
            .find(|line| !line.is_empty() && !line.starts_with("#[") && !line.starts_with("//"))
            .and_then(module_name);
        let (Some(declared), Some(expected)) = (declared, expected_name(target)) else {
            continue;
        };
        if declared != expected {
            failures.push(format!(
                "{}:{}: #[path = \"{target}\"] declares mod {declared}; name the module {expected} after its file, or move the file",
                path.display(),
                index + 1
            ));
        }
    }
    failures
}

/// 返回路径字面量与同一行 `]` 之后的剩余文本。
fn path_attribute(line: &str) -> Option<(&str, &str)> {
    let value = line
        .trim()
        .strip_prefix("#[path")?
        .trim_start()
        .strip_prefix('=')?;
    let value = value.trim_start().strip_prefix('"')?;
    let (target, rest) = value.split_once('"')?;
    let rest = rest.trim_start().strip_prefix(']')?.trim();
    Some((target, rest))
}

pub(super) fn module_name(line: &str) -> Option<&str> {
    let line = match line.strip_prefix("pub(") {
        Some(rest) => rest.split_once(')')?.1.trim_start(),
        None => line.strip_prefix("pub ").map_or(line, str::trim_start),
    };
    let name = line.strip_prefix("mod ")?.trim_start();
    let name = name.strip_prefix("r#").unwrap_or(name);
    let end = name
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(name.len());
    (end > 0).then_some(&name[..end])
}

fn expected_name(target: &str) -> Option<&str> {
    let target = Path::new(target);
    match target.file_name()?.to_str()? {
        "mod.rs" => target.parent()?.file_name()?.to_str(),
        _ => target.file_stem()?.to_str(),
    }
}
