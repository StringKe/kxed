//! 核对全仓生产代码中的 `ConfigSection` 接线完整性：
//! 1. 凡手写 `impl ConfigSection for T`，源码中必须存在对应的 `config_section!(T ...)` 注册；
//! 2. `crates/plugins/src/` 下所有 `config_section!(...)` 必须显式声明 `owners = [...]`。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MACRO_CALL: &str = "config_section!(";

/// 对给定生产源码映射（相对路径 -> 源码文本）执行 `ConfigSection` 接线检查。
pub(crate) fn violations(files: &BTreeMap<String, String>) -> Vec<String> {
    let mut impls: Vec<(String, String)> = Vec::new();
    let mut registered: BTreeSet<String> = BTreeSet::new();
    let mut found = Vec::new();

    for (path, raw_source) in files {
        let code = strip_test_items(&strip_comments(raw_source));
        let is_plugin = path.starts_with("crates/plugins/src/");

        for ty in find_config_section_impls(&code) {
            impls.push((path.clone(), ty));
        }

        for (ty, args) in find_config_section_macros(&code) {
            registered.insert(ty.clone());
            if is_plugin && !has_non_empty_owners(&args) {
                found.push(format!(
                    "{path}: `config_section!({ty})` under crates/plugins/src/ must declare `owners = [...]`"
                ));
            }
        }
    }

    for (path, ty) in impls {
        if !registered.contains(&ty) {
            found.push(format!(
                "{path}: `impl ConfigSection for {ty}` is missing a matching `config_section!({ty}, ...)` registration"
            ));
        }
    }

    found
}

/// 扫描 `crates/*/src` 下所有非测试 `.rs` 文件并核对 `ConfigSection` 接线完整性。
pub(crate) fn workspace_violations(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join("crates")) else {
        return Vec::new();
    };
    let mut files = BTreeMap::new();
    for entry in entries.flatten() {
        let src_dir = entry.path().join("src");
        if src_dir.is_dir() {
            collect_prod_rs(root, &src_dir, &mut files);
        }
    }
    violations(&files)
}

fn collect_prod_rs(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                collect_prod_rs(root, &path, out);
            }
            continue;
        }
        if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            if let Ok(text) = std::fs::read_to_string(&path) {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, text);
            }
        }
    }
}

/// 去掉行注释与块注释（保留换行与字符串字面量），避免文档注释示例误触发。
fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        if in_string {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                out.push_str(&source[i..i + 2]);
                i += 2;
                continue;
            }
            in_string = bytes[i] != b'"';
            let ch = source[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if bytes[i] == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
        } else {
            let ch = source[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// 跳过 `#[cfg(test)]` 与 `#[cfg(all(test, ...))]` 修饰的整个 item（`mod tests { ... }` 或单行语句）。
fn strip_test_items(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(pos) = find_cfg_test_attr(rest) {
        out.push_str(&rest[..pos]);
        let after_attr = &rest[pos..];
        let Some(end_attr) = find_matching_delim(after_attr, b'[', b']') else {
            return out;
        };
        let mut cursor = after_attr[end_attr + 1..].trim_start();
        while cursor.starts_with("#[") {
            let Some(end) = find_matching_delim(cursor, b'[', b']') else {
                break;
            };
            cursor = cursor[end + 1..].trim_start();
        }
        match (cursor.find('{'), cursor.find(';')) {
            (Some(b), Some(s)) if s < b => rest = &cursor[s + 1..],
            (Some(b), _) => match find_matching_delim(&cursor[b..], b'{', b'}') {
                Some(end_brace) => rest = &cursor[b + end_brace + 1..],
                None => return out,
            },
            (None, Some(s)) => rest = &cursor[s + 1..],
            (None, None) => return out,
        }
    }
    out.push_str(rest);
    out
}

fn find_cfg_test_attr(source: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(idx) = source[offset..].find("#[cfg(") {
        let start = offset + idx;
        let tail = &source[start..];
        let end = find_matching_delim(tail, b'[', b']')?;
        let inner = tail[6..end].trim_end_matches(')');
        let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
        if compact == "test"
            || compact.starts_with("all(test,")
            || compact.contains(",test)")
            || compact.contains(",test,")
        {
            return Some(start);
        }
        offset = start + end + 1;
    }
    None
}

fn find_matching_delim(text: &str, open: u8, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        if in_string {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            in_string = bytes[i] != b'"';
        } else if bytes[i] == b'"' {
            in_string = true;
        } else if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_config_section_impls(code: &str) -> Vec<String> {
    let mut result = Vec::new();
    for (idx, _) in code.match_indices("ConfigSection") {
        let before = code[..idx].trim_end();
        let is_impl_trait = before.ends_with("impl")
            || before.ends_with("::")
                && before.rfind("impl").is_some_and(|i| {
                    let between = &before[i + 4..];
                    !between.contains([';', '{', '}'])
                });
        if !is_impl_trait {
            continue;
        }
        let after = code[idx + "ConfigSection".len()..].trim_start();
        let Some(after_for) = after.strip_prefix("for") else {
            continue;
        };
        if after_for.starts_with(char::is_whitespace) {
            if let Some(ty) = extract_type_ident(after_for.trim_start()) {
                result.push(ty);
            }
        }
    }
    result
}

fn find_config_section_macros(code: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    for (idx, _) in code.match_indices(MACRO_CALL) {
        let paren_start = idx + MACRO_CALL.len() - 1;
        let Some(paren_end) = find_matching_delim(&code[paren_start..], b'(', b')') else {
            continue;
        };
        let args = &code[paren_start + 1..paren_start + paren_end];
        if let Some(ty) = extract_type_ident(args.trim_start()) {
            result.push((ty, args.to_owned()));
        }
    }
    result
}

fn extract_type_ident(text: &str) -> Option<String> {
    let path: String = text
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
        .collect();
    let last = path.rsplit("::").next()?;
    last.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        .then(|| last.to_owned())
}

fn has_non_empty_owners(args: &str) -> bool {
    let Some((_, after)) = args.split_once("owners") else {
        return false;
    };
    let Some(after) = after.trim_start().strip_prefix('=') else {
        return false;
    };
    let after = after.trim_start();
    if !after.starts_with('[') {
        return false;
    }
    find_matching_delim(after, b'[', b']').is_some_and(|end| !after[1..end].trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::violations;
    use std::collections::BTreeMap;

    #[test]
    fn flags_missing_config_section_macro_and_missing_plugin_owners() {
        let mut files = BTreeMap::new();
        files.insert(
            "crates/core/src/unregistered.rs".to_owned(),
            "impl ConfigSection for OrphanConfig { const NAMESPACE: &'static str = \"orphan\"; }"
                .to_owned(),
        );
        files.insert(
            "crates/plugins/src/demo/config.rs".to_owned(),
            "kxed_core::config_section!(DemoConfig, secret_keys = [\"psk\"]);\nimpl ConfigSection for DemoConfig {}".to_owned(),
        );
        files.insert(
            "crates/plugins/src/good/config.rs".to_owned(),
            "kxed_core::config_section!(GoodConfig, owners = [crate::good::GoodPlugin]);\nimpl ConfigSection for GoodConfig {}".to_owned(),
        );
        files.insert(
            "crates/runtime/src/sample.rs".to_owned(),
            "/// impl ConfigSection for DocOnly {}\n#[cfg(test)]\nmod tests {\n    impl ConfigSection for TestOnly {}\n}\n".to_owned(),
        );

        let found = violations(&files);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found
                .iter()
                .any(|msg| msg.contains("OrphanConfig") && msg.contains("config_section!")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|msg| msg.contains("DemoConfig") && msg.contains("owners = [...]")),
            "{found:?}"
        );
    }
}
