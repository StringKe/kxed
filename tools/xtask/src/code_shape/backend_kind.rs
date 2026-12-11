use super::request_context::prod_code_lines;
use std::path::Path;

/// 插件存储后端配置枚举必须兼容 `sql`/`database` 与 `valkey`/`redis` 别名，且生产代码禁用 `KEYS *` 全量扫描。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if !normalized.starts_with("crates/plugins/src/") || super::is_test_file(path) {
        return Vec::new();
    }
    let prod = prod_code_lines(lines);
    let mut failures = Vec::new();
    check_backend_kind_aliases(path, &prod, &mut failures);
    check_redis_keys_scan(path, &prod, &mut failures);
    failures
}

fn check_backend_kind_aliases(path: &Path, prod: &[(usize, &str)], failures: &mut Vec<String>) {
    let mut in_enum = false;
    let mut depth: usize = 0;
    let mut attrs: Vec<&str> = Vec::new();
    for &(line_number, code) in prod {
        let trimmed = code.trim();
        if !in_enum {
            if is_backend_kind_enum(trimmed) {
                in_enum = true;
                depth = brace_delta_open(trimmed);
                attrs.clear();
            }
            continue;
        }
        if depth == 1 {
            if trimmed.starts_with("#[") {
                attrs.push(trimmed);
            } else if is_variant(trimmed, "Database") {
                if !attrs.iter().any(|attr| attr.contains("alias = \"sql\"")) {
                    failures.push(format!(
                        "{}:{line_number}: BackendKind::Database must carry #[serde(alias = \"sql\")]",
                        path.display()
                    ));
                }
                attrs.clear();
            } else if is_variant(trimmed, "Redis") {
                if !attrs.iter().any(|attr| attr.contains("alias = \"valkey\"")) {
                    failures.push(format!(
                        "{}:{line_number}: BackendKind::Redis must carry #[serde(alias = \"valkey\")]",
                        path.display()
                    ));
                }
                attrs.clear();
            } else if !trimmed.is_empty() && !trimmed.starts_with('}') {
                attrs.clear();
            }
        }
        for ch in trimmed.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    in_enum = false;
                    attrs.clear();
                    break;
                }
            }
        }
    }
}

fn check_redis_keys_scan(path: &Path, prod: &[(usize, &str)], failures: &mut Vec<String>) {
    for &(line_number, code) in prod {
        let upper = code.to_ascii_uppercase();
        if upper.contains("\"KEYS *\"")
            || upper.contains("'KEYS *'")
            || code.contains(".keys(\"*\")")
        {
            failures.push(format!(
                "{}:{line_number}: forbids Redis KEYS * scan in plugin production code",
                path.display()
            ));
        }
    }
}

fn is_backend_kind_enum(trimmed: &str) -> bool {
    let Some(pos) = trimmed.find("enum ") else {
        return false;
    };
    let after = trimmed[pos + "enum ".len()..].trim_start();
    let name: String = after
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .collect();
    name.ends_with("BackendKind") && trimmed.contains('{')
}

fn brace_delta_open(code: &str) -> usize {
    let mut depth = 0usize;
    for ch in code.chars() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
        }
    }
    depth
}

fn is_variant(trimmed: &str, name: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix(name) else {
        return false;
    };
    rest.is_empty()
        || rest.starts_with(',')
        || rest.starts_with('(')
        || rest.starts_with('{')
        || rest.starts_with(' ')
}
