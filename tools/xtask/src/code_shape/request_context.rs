use std::path::Path;

/// 仅 `crates/core/src/request/` 与测试工具负责构造底层 `RequestContext`。
const CORE_OWNERS: &[&str] = &["crates/core/src/request/", "crates/core/src/testing/"];
/// 极少数没有父级 `RequestContext` 的边界入口（如 Livecell `Viewer` 桥接与无父级受限 MCP 兜底）显式登记。
const INGRESS_BRIDGES: &[&str] = &[
    "crates/plugins/src/livecell/procedures/mod.rs",
    "crates/plugins/src/rpc/mcp/restricted/context.rs",
];
const CONSTRUCTORS: &[&str] = &[
    "RequestContext::new(",
    "RequestContext::with_deadline(",
    "RequestContext::with_cancel(",
];
const SETTERS: &[&str] = &[".set_identities(", ".set_principal("];

/// 禁止跨边界手拷 `RequestContext`：生产代码须经 `fork_*` / `for_background` / `for_audit` 派生，防止漏拷安全字段。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if !normalized.starts_with("crates/")
        || super::is_test_file(path)
        || CORE_OWNERS
            .iter()
            .any(|prefix| normalized.starts_with(prefix))
        || INGRESS_BRIDGES.contains(&normalized.as_str())
    {
        return Vec::new();
    }
    let mut has_constructor = false;
    let mut setter_lines = Vec::new();
    for (line_number, code) in prod_code_lines(lines) {
        if CONSTRUCTORS.iter().any(|needle| code.contains(needle)) {
            has_constructor = true;
        }
        if SETTERS.iter().any(|needle| code.contains(needle)) {
            setter_lines.push(line_number);
        }
    }
    if !has_constructor {
        return Vec::new();
    }
    setter_lines
        .into_iter()
        .map(|line_number| {
            format!(
                "{}:{line_number}: manually assembles RequestContext with set_identities/set_principal; use fork_detached, fork_cancellable, fork_scoped_identity, fork_with_override, for_background or for_audit",
                path.display()
            )
        })
        .collect()
}

/// 剥离行注释与内联 `#[cfg(test)]` 块，只保留生产代码行与 1-based 行号。
pub(super) fn prod_code_lines<'a>(lines: &'a [&'a str]) -> Vec<(usize, &'a str)> {
    let mut state = crate::rust_lines::RustLines::default();
    let has_tests = lines
        .iter()
        .any(|line| line.contains("#[cfg(") && line.contains("test"));
    let mut kept = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if has_tests && state.split(line).2 {
            continue;
        }
        kept.push((index + 1, strip_line_comment(line)));
    }
    kept
}

pub(super) fn strip_line_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return &line[..i];
        }
        i += 1;
    }
    line
}
