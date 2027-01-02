mod backend_kind;
mod binaries;
mod comments;
mod css_calc;
mod css_contract;
mod css_layers;
mod css_logical;
mod css_media;
mod css_source;
mod css_tokens;
mod frontend_inline;
mod icons;
mod large_futures;
mod layout;
mod limits;
mod loom_cfg;
pub(crate) mod naming;
mod request_context;
mod scaffolds;
mod solid_v2;
mod sql_isolation;
mod waits;
mod wire_names;

use crate::support;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

const MAX_FILE_LINES: usize = 350;
/// 纯测试文件与观测规则测试文件的行数上限：避免为躲避 350 行红线产生大量无语义测试碎片。
const MAX_TEST_FILE_LINES: usize = 500;
/// 通过时列出达到这个行数的生产代码文件，提前按职责规划拆分。
const NEAR_FILE_LINES: usize = 300;
const MAX_COMMENT_LINES: usize = 3;
const SOURCE_SUFFIXES: &[&str] = &[
    "c", "cc", "cpp", "css", "cjs", "cts", "env", "go", "h", "hpp", "java", "js", "jsx", "json",
    "kt", "less", "lua", "mjs", "mts", "py", "rb", "rs", "scss", "sh", "swift", "toml", "ts",
    "tsx", "yaml", "yml", "conf", "service",
];
const SOURCE_NAMES: &[&str] = &[
    ".dockerignore",
    "Caddyfile",
    "Containerfile",
    "Dockerfile",
    "Justfile",
    "Makefile",
];
const GENERATED_NAMES: &[&str] = &["npm-shrinkwrap.json", "package-lock.json", "pnpm-lock.yaml"];
/// 打过补丁的上游 crate 与 vendor 的浏览器构建保持上游原样，形状由上游维护；
/// vendor 文件逐字节等于上游发布物，校验值记在同目录 README。
const THIRD_PARTY: &str = "third_party/";
const VENDORED_ASSETS: &str = "/assets/vendor/";
/// 全部由 `crates/livecell/web/` 打包或原样复制生成，规则检查源码；没有来源的文件由 `web/build/copy-static.ts` 拒绝。
const LIVECELL_OUTPUTS: &str = "crates/livecell/assets/";
/// 客户端生成器与 `vite plugin` 的 golden 及示例生成产物逐字节等于命令输出，由 `--check` 与测试比对，形状跟随产物本身。
const GENERATED_CLIENTS: &str = "/tests/generated/";
const GENERATED_EXAMPLE_OUTPUTS: &[&str] = &[
    "examples/web-spa/web/src/kxed-rpc.ts",
    "examples/web-spa/web/kxed-vite.ts",
];

pub fn run(args: Vec<String>) -> Result<()> {
    validate_args(&args)?;
    let root = support::workspace_root();
    let files = repository_files(&root)?;
    let mut failures = Vec::new();
    let mut sizes = Vec::new();
    for path in &files {
        let (lines, found) = audit_path(path)?;
        failures.extend(found);
        let rel = shown(path);
        if !is_test_file(&rel) && !is_stylesheet(&rel) {
            sizes.push((rel, lines));
        }
    }
    let names: Vec<String> = files
        .iter()
        .filter_map(|path| path.strip_prefix(&root).ok())
        .filter_map(|path| path.to_str().map(str::to_owned))
        .collect();
    failures.extend(layout::paired_failures(&names));
    failures.extend(naming::path_failures(&names));
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    failures.extend(wire_names::failures(
        &binaries::binaries(&names, &read),
        &read,
    ));
    failures.extend(wire_names::stale_exemptions(&read));
    failures.extend(css_contract::failures(&read));
    if failures.is_empty() {
        println!(
            "PASS: {} code files are <= {MAX_FILE_LINES} lines, comment blocks are <= {MAX_COMMENT_LINES} lines, modules with submodules use mod.rs, #[path] keeps module names, shared test limits are not copied, tests do not wait under literal durations, no binary declares a Task or Event name twice, names follow docs/maintainers/NAMING.md, Livecell CSS reads design tokens, keeps its rules inside the four cascade layers, uses range media queries on the Mantine breakpoints and writes margins, paddings, text alignment, float and clear in logical directions, menu.css matches the generated menu contract, UI icons go through sdui::icons, Livecell adds no inline front-end code outside the frontend_inline baseline, and SolidJS packages/configs enforce v2",
            files.iter().filter(|path| !is_stylesheet(path)).count()
        );
        let near = near_limit(sizes);
        if !near.is_empty() {
            println!(
                "NOTE: {} code files have {NEAR_FILE_LINES} lines or more; split them by responsibility before they pass {MAX_FILE_LINES}:",
                near.len()
            );
            for (path, lines) in near {
                println!("  {}: {lines} lines", path.display());
            }
        }
        return Ok(());
    }
    for failure in failures {
        eprintln!("FAIL: {failure}");
    }
    anyhow::bail!("code shape contract failed")
}

fn validate_args(args: &[String]) -> Result<()> {
    if args.is_empty() {
        return Ok(());
    }
    bail!("code-shape accepts no arguments")
}

fn repository_files(root: &Path) -> Result<Vec<PathBuf>> {
    let output = support::output(
        Command::new("git")
            .args([
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
            ])
            .current_dir(root),
    )?;
    let names = output.stdout.split(|byte| *byte == 0);
    let mut files = Vec::new();
    for name in names.filter(|name| !name.is_empty()) {
        let name = std::str::from_utf8(name).context("git returned a non-UTF-8 path")?;
        let path = root.join(Path::new(name));
        if is_owned(name) && path.is_file() && is_source_file(&path) {
            files.push(path);
        }
    }
    Ok(files)
}

fn is_owned(name: &str) -> bool {
    let vendored =
        name.contains(VENDORED_ASSETS) || (name.contains("/assets/") && name.contains("/vendor/"));
    let generated = name.starts_with(LIVECELL_OUTPUTS)
        || name.contains(GENERATED_CLIENTS)
        || (name.contains("/tests/") && name.contains("/generated/"))
        || GENERATED_EXAMPLE_OUTPUTS.contains(&name);
    !name.starts_with(THIRD_PARTY) && !vendored && !generated
}

fn is_source_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if GENERATED_NAMES.contains(&name) {
        return false;
    }
    if SOURCE_NAMES.contains(&name)
        || name.starts_with("Containerfile.")
        || name.starts_with("Dockerfile.")
    {
        return true;
    }
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        return SOURCE_SUFFIXES.contains(&extension);
    }
    let Ok(mut source) = File::open(path) else {
        return false;
    };
    let mut prefix = [0_u8; 256];
    let Ok(length) = source.read(&mut prefix) else {
        return false;
    };
    prefix[..length].starts_with(b"#!")
}

/// 没超限、行数达到 [`NEAR_FILE_LINES`] 的文件，按行数从多到少，同行数按路径。
fn near_limit(mut sizes: Vec<(PathBuf, usize)>) -> Vec<(PathBuf, usize)> {
    sizes.retain(|(_, lines)| (NEAR_FILE_LINES..=MAX_FILE_LINES).contains(lines));
    sizes.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    sizes
}

fn shown(path: &Path) -> PathBuf {
    path.strip_prefix(support::workspace_root())
        .unwrap_or(path)
        .to_path_buf()
}

/// 返回物理行数与违反的规则。
fn audit_path(path: &Path) -> Result<(usize, Vec<String>)> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let lines: Vec<_> = source.lines().collect();
    let shown = shown(path);
    let mut failures = Vec::new();
    let is_manifest = path.file_name().and_then(|name| name.to_str()) == Some("Cargo.toml");
    let line_limit = if is_test_file(&shown) {
        MAX_TEST_FILE_LINES
    } else {
        MAX_FILE_LINES
    };
    if !is_manifest && !is_stylesheet(path) && lines.len() > line_limit {
        failures.push(format!(
            "{}:1: code file has {} lines (limit: {line_limit})",
            shown.display(),
            lines.len()
        ));
    }
    failures.extend(comments::failures(&shown, &lines, MAX_COMMENT_LINES));
    failures.extend(limits::failures(&shown, &lines));
    failures.extend(waits::failures(&shown, &lines));
    failures.extend(css_tokens::failures(&shown, &lines));
    failures.extend(css_logical::failures(&shown, &lines));
    failures.extend(css_media::failures(&shown, &lines));
    failures.extend(css_layers::failures(&shown, &lines));
    failures.extend(icons::failures(&shown, &lines));
    failures.extend(frontend_inline::failures(&shown, &lines));
    failures.extend(layout::renamed_path_modules(&shown, &lines));
    failures.extend(naming::file_failures(&shown, &lines));
    failures.extend(request_context::failures(&shown, &lines));
    failures.extend(backend_kind::failures(&shown, &lines));
    failures.extend(loom_cfg::failures(&shown, &lines));
    failures.extend(large_futures::failures(&shown, &lines));
    failures.extend(scaffolds::failures(&shown));
    failures.extend(solid_v2::failures(&shown, &lines));
    failures.extend(sql_isolation::failures(&shown, &lines));
    Ok((lines.len(), failures))
}

/// 样式文件不设行数上限。
fn is_stylesheet(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "css")
}

fn is_test_file(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    text.starts_with("tests/")
        || text.contains("/tests/")
        || text.contains("/__tests__/")
        || text.contains("/e2e/")
        || file_name == "tests.rs"
        || file_name.ends_with("_tests.rs")
        || file_name.ends_with(".test.mjs")
        || file_name.ends_with(".test.ts")
        || file_name.ends_with(".test.tsx")
        || file_name.ends_with(".test.yaml")
}

#[cfg(test)]
mod backend_kind_tests;
#[cfg(test)]
mod css_calc_tests;
#[cfg(test)]
mod css_contract_tests;
#[cfg(test)]
mod css_layers_tests;
#[cfg(test)]
mod css_logical_tests;
#[cfg(test)]
mod css_media_tests;
#[cfg(test)]
mod css_tokens_tests;
#[cfg(test)]
mod frontend_inline_tests;
#[cfg(test)]
mod icons_tests;
#[cfg(test)]
mod large_futures_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod loom_cfg_tests;
#[cfg(test)]
mod request_context_tests;
#[cfg(test)]
mod scaffolds_tests;
#[cfg(test)]
mod solid_v2_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits_tests;
#[cfg(test)]
mod wire_names_tests;
