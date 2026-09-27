//! `cargo test --doc` 对每个 library 串行跑一次 `rustdoc --test`，没有代码块的 crate 也要完整展开一遍；
//! 这里先找出 rustdoc 里真正有代码块的 package，只对它们跑 doctest。没有代码块的 crate 产生不了 doctest，覆盖不变。

use crate::support;
use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FENCE: &str = "```";

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let packages = documented_packages(&support::cargo_metadata(&root)?)?;
    if packages.is_empty() {
        println!("no rustdoc code block in the workspace; nothing to doctest");
        return Ok(());
    }
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", "target/all-features")
        .args(["test", "--locked", "--all-features", "--doc"]);
    for package in &packages {
        command.args(["-p", package]);
    }
    support::run(&mut command)
}

/// 带 library target 且 rustdoc 含代码块的 workspace package，按名字排序。
pub(super) fn documented_packages(metadata: &Value) -> Result<Vec<String>> {
    let packages = metadata["packages"]
        .as_array()
        .context("cargo metadata omitted packages")?;
    let mut selected = Vec::new();
    for package in packages {
        let name = package["name"].as_str().context("package without name")?;
        let Some(source) = library_source(package) else {
            continue;
        };
        let directory = source.parent().context("library source without parent")?;
        if has_doc_code(directory)? {
            selected.push(name.to_string());
        }
    }
    selected.sort();
    Ok(selected)
}

fn library_source(package: &Value) -> Option<PathBuf> {
    package["targets"].as_array()?.iter().find_map(|target| {
        let kinds = target["kind"].as_array()?;
        let library = kinds
            .iter()
            .any(|kind| matches!(kind.as_str(), Some("lib" | "rlib" | "proc-macro")));
        library.then(|| target["src_path"].as_str().map(PathBuf::from))?
    })
}

/// 扫描 library 源码目录下全部 `.rs`；判定宁宽勿窄，拿不准的写法都算有代码块。
pub(super) fn has_doc_code(directory: &Path) -> Result<bool> {
    for entry in fs::read_dir(directory).with_context(|| format!("read {}", directory.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            if has_doc_code(&path)? {
                return Ok(true);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source =
                fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            if file_has_doc_code(&path, &source) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn file_has_doc_code(path: &Path, source: &str) -> bool {
    if (source.contains("/**") || source.contains("/*!")) && source.contains(FENCE) {
        return true;
    }
    source.lines().any(|line| {
        let line = line.trim_start();
        let comment = (line.starts_with("///") || line.starts_with("//!")) && line.contains(FENCE);
        let attribute =
            line.contains("doc") && (line.contains(FENCE) || line.contains("include_str!"));
        comment || (attribute && included_has_code(path, line))
    })
}

/// `#[doc = include_str!("x.md")]` 只在被引入的文件含代码块时算数；路径不是字面量时无法确认，按有处理。
fn included_has_code(path: &Path, line: &str) -> bool {
    if line.contains(FENCE) {
        return true;
    }
    let Some(literal) = line
        .split("include_str!(\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
    else {
        return true;
    };
    let included = path.parent().unwrap_or(Path::new(".")).join(literal);
    fs::read_to_string(included).map_or(true, |text| text.contains(FENCE))
}

#[cfg(test)]
mod tests {
    use super::{documented_packages, has_doc_code};
    use serde_json::json;
    use std::fs;

    fn crate_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn doc_comments_with_a_fence_anywhere_in_the_library_tree_count() {
        let nested = crate_with(&[
            ("src/lib.rs", "mod a;\n"),
            (
                "src/a/b.rs",
                "    /// ```\n    /// x();\n    /// ```\nfn b() {}\n",
            ),
        ]);
        assert!(has_doc_code(&nested.path().join("src")).unwrap());
        let inner = crate_with(&[("src/lib.rs", "//! ```rust\n//! ```\n")]);
        assert!(has_doc_code(&inner.path().join("src")).unwrap());
        let block = crate_with(&[("src/lib.rs", "/** ```\nx\n``` */\nfn a() {}\n")]);
        assert!(has_doc_code(&block.path().join("src")).unwrap());
    }

    #[test]
    fn an_included_readme_counts_only_when_it_has_a_fence() {
        let with = crate_with(&[
            ("src/lib.rs", "#![doc = include_str!(\"../README.md\")]\n"),
            ("README.md", "# A\n\n```rust\nx();\n```\n"),
        ]);
        assert!(has_doc_code(&with.path().join("src")).unwrap());
        let without = crate_with(&[
            ("src/lib.rs", "#![doc = include_str!(\"../README.md\")]\n"),
            ("README.md", "# A\n\nprose only\n"),
        ]);
        assert!(!has_doc_code(&without.path().join("src")).unwrap());
        let computed = crate_with(&[(
            "src/lib.rs",
            "#![doc = include_str!(concat!(env!(\"OUT_DIR\"), \"/x.md\"))]\n",
        )]);
        assert!(has_doc_code(&computed.path().join("src")).unwrap());
    }

    #[test]
    fn plain_comments_and_code_strings_do_not_count() {
        let plain = crate_with(&[(
            "src/lib.rs",
            "// ```\nconst A: &str = \"```\";\n/// prose\nfn a() {}\n",
        )]);
        assert!(!has_doc_code(&plain.path().join("src")).unwrap());
    }

    #[test]
    fn only_libraries_with_doc_code_are_selected_in_name_order() {
        let documented = crate_with(&[("src/lib.rs", "/// ```\n/// ```\npub fn a() {}\n")]);
        let bare = crate_with(&[("src/lib.rs", "pub fn a() {}\n")]);
        let binary = crate_with(&[("src/main.rs", "/// ```\n/// ```\nfn main() {}\n")]);
        let target = |root: &tempfile::TempDir, kind: &str, file: &str| json!({"kind": [kind], "src_path": root.path().join(file)});
        let metadata = json!({"packages": [
            {"name": "zeta", "targets": [target(&documented, "lib", "src/lib.rs")]},
            {"name": "bare", "targets": [target(&bare, "lib", "src/lib.rs")]},
            {"name": "bin-only", "targets": [target(&binary, "bin", "src/main.rs")]},
            {"name": "alpha", "targets": [target(&documented, "proc-macro", "src/lib.rs")]},
        ]});
        assert_eq!(documented_packages(&metadata).unwrap(), ["alpha", "zeta"]);
    }
}
