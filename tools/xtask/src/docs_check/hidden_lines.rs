//! 文档同时被 rustdoc 编译和直接阅读：rustdoc 的隐藏行（行首 `# `）在 rustdoc 里被藏起来，在 GitHub、IDE 预览和文档站里
//! 原样显示，读者看到的是一段带井号的代码。示例要写成正常代码，rustdoc 照常编译。

use super::markdown::outline;
use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

/// info string 为空时 rustdoc 按 Rust 编译，因此也算 Rust 块。
fn is_rust(info: &str) -> bool {
    let first = info
        .split([',', ' ', '\t'])
        .next()
        .unwrap_or_default()
        .trim();
    first.is_empty() || first == "rust"
}

pub(super) fn check(document: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for fence in outline(source).fences {
        if !is_rust(&fence.info) {
            continue;
        }
        for (offset, line) in fence.body.lines().enumerate() {
            if line.trim_start().starts_with("# ") {
                let number = fence.line + offset + 1;
                failures.push(format!(
                    "{document}:{number}: a rustdoc hidden line (`# `) shows up in Markdown renderers; write the line as normal code"
                ));
            }
        }
    }
    failures
}

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    for path in tracked.files().filter(|path| path.ends_with(".md")) {
        failures.extend(check(path, &read(root, path)?));
    }
    Ok(failures)
}
