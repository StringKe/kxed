use std::ffi::OsStr;
use std::path::{Component, Path};

const SVG_SCOPES: &[&str] = &["crates/livecell/src", "examples"];
const BARE_SYMBOL_SCOPE: &str = "crates/livecell/src";

/// 允许手写 SVG 的目录：统一图标包本身、环形进度与图表/迷你图。
const SVG_ALLOWED_DIRS: &[&str] = &[
    "crates/livecell/src/sdui/icons",
    "crates/livecell/src/sdui/feedback/progress",
    "crates/livecell/src/sdui/widgets",
];

/// 允许手写 SVG 的单文件：整页插画、空态、内置单测/fuzz 样例与示例占位缩略图生成器。
const SVG_ALLOWED_FILES: &[&str] = &[
    "crates/livecell/src/sdui/feedback/illustration.rs",
    "crates/livecell/src/sdui/feedback/empty.rs",
    "crates/livecell/src/lint/access.rs",
    "crates/livecell/src/sdui/notification/fuzz.rs",
    "examples/full-admin/src/media.rs",
];

/// 临时白名单：待本轮并行图标迁移分支合入后由 coordinator 移除。
const SVG_TEMP_ALLOWED_FILES: &[&str] = &[
    "crates/livecell/src/sdui/fields/rich_text/toolbar.rs",
    "examples/site/src/layout/icons.rs",
    "examples/site/src/library/render/code.rs",
];

const SVG_PATTERNS: &[&str] = &["<svg", "HtmlElement::new(\"svg\")"];
const BARE_SYMBOL_ICONS: &[&str] = &[
    "Html::text(\"×\")",
    "Html::text(\"›\")",
    "Html::text(\"‹\")",
    "Html::text(\"+\")",
];

/// 禁止在白名单外手写 UI `<svg>`，并禁止在 Livecell 源码里用裸字符充当图标。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(OsStr::to_str) != Some("rs") || is_test_file(path) {
        return Vec::new();
    }
    let check_svg = in_svg_scope(path) && !is_svg_allowed(path);
    let check_bare = path.starts_with(BARE_SYMBOL_SCOPE);
    if !check_svg && !check_bare {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let line_number = index + 1;
        if check_svg && SVG_PATTERNS.iter().any(|pattern| line.contains(pattern)) {
            failures.push(format!(
                "{}:{line_number}: hand-written SVG outside icon allowlist; use sdui::icons instead",
                path.display()
            ));
        }
        if check_bare {
            for pattern in BARE_SYMBOL_ICONS {
                if line.contains(pattern) {
                    failures.push(format!(
                        "{}:{line_number}: uses bare symbol `{pattern}` as an icon; use sdui::icons instead",
                        path.display()
                    ));
                }
            }
        }
    }
    failures
}

fn in_svg_scope(path: &Path) -> bool {
    SVG_SCOPES.iter().any(|scope| path.starts_with(scope))
}

fn is_svg_allowed(path: &Path) -> bool {
    SVG_ALLOWED_DIRS.iter().any(|dir| path.starts_with(dir))
        || SVG_ALLOWED_FILES.iter().any(|file| path == Path::new(file))
        || SVG_TEMP_ALLOWED_FILES
            .iter()
            .any(|file| path == Path::new(file))
}

fn is_test_file(path: &Path) -> bool {
    path.components()
        .any(|component| component == Component::Normal(OsStr::new("tests")))
        || path
            .file_stem()
            .and_then(OsStr::to_str)
            .is_some_and(|stem| stem == "tests" || stem.ends_with("_tests"))
}
