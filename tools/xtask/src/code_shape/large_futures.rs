use std::path::Path;

const OWN_FILES: &[&str] = &[
    "tools/xtask/src/code_shape/large_futures.rs",
    "tools/xtask/src/code_shape/large_futures_tests.rs",
];
const SCOPED_PREFIXES: &[&str] = &["crates/", "tools/", "examples/", "benchmark/"];

/// 禁止静默绕过 `clippy::large_futures`：一律拒绝 `allow`，仅允许带非空 `reason = "..."` 的 `expect`。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if OWN_FILES.contains(&normalized.as_str())
        || !SCOPED_PREFIXES
            .iter()
            .any(|prefix| normalized.starts_with(prefix))
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (line, attr) in collect_attributes(lines) {
        if !contains_word(&attr, "large_futures") {
            continue;
        }
        if has_lint_call(&attr, "allow", "large_futures").is_some() {
            found.push(format!(
                "{}:{line}: forbidden `allow(clippy::large_futures)`; split large futures with `Box::pin(...)` or use `#[expect(clippy::large_futures, reason = \"...\")]` with an explicit justification",
                path.display()
            ));
            continue;
        }
        if let Some(args) = has_lint_call(&attr, "expect", "large_futures")
            && !has_non_empty_reason(&args)
        {
            found.push(format!(
                "{}:{line}: `expect(clippy::large_futures)` requires a non-empty `reason = \"...\"`; split large futures with `Box::pin(...)` when possible",
                path.display()
            ));
        }
    }
    found
}

/// 扫描 Rust 源码里的属性 `#[...]` / `#![...]`，忽略注释与字符串字面量，返回 `(1-based 起始行号, 属性正文)`。
fn collect_attributes(lines: &[&str]) -> Vec<(usize, String)> {
    let source = lines.join("\n");
    let bytes = source.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    let mut line = 1usize;
    let mut block_comment = 0usize;
    while i < bytes.len() {
        if block_comment > 0 {
            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                block_comment += 1;
                i += 2;
            } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                block_comment -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = skip_to_newline(bytes, i + 2);
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            block_comment = 1;
            i += 2;
            continue;
        }
        if let Some(next) = skip_string(bytes, i, &mut line) {
            i = next;
            continue;
        }
        if bytes[i] == b'#' {
            let start_line = line;
            let open = if bytes.get(i + 1) == Some(&b'[') {
                Some(i + 2)
            } else if bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[') {
                Some(i + 3)
            } else {
                None
            };
            if let Some(body_start) = open {
                let (body, next) = read_bracket_body(bytes, body_start, &mut line);
                attrs.push((start_line, body));
                i = next;
                continue;
            }
        }
        if bytes[i] == b'\n' {
            line += 1;
        }
        i += 1;
    }
    attrs
}

fn read_bracket_body(bytes: &[u8], mut i: usize, line: &mut usize) -> (String, usize) {
    let mut depth = 1usize;
    let mut out = String::new();
    let mut block_comment = 0usize;
    while i < bytes.len() && depth > 0 {
        if block_comment > 0 {
            if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                block_comment += 1;
                i += 2;
            } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                block_comment -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    *line += 1;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = skip_to_newline(bytes, i + 2);
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            block_comment = 1;
            i += 2;
            continue;
        }
        let str_start = i;
        if let Some(next) = skip_string(bytes, i, line) {
            out.push_str(&String::from_utf8_lossy(&bytes[str_start..next]));
            i = next;
            continue;
        }
        match bytes[i] {
            b'[' => {
                depth += 1;
                out.push('[');
            }
            b']' => {
                depth -= 1;
                if depth > 0 {
                    out.push(']');
                }
            }
            b'\n' => {
                *line += 1;
                out.push(' ');
            }
            ch => out.push(ch as char),
        }
        i += 1;
    }
    (out, i)
}

fn skip_to_newline(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

fn skip_string(bytes: &[u8], i: usize, line: &mut usize) -> Option<usize> {
    if bytes[i] == b'"' {
        return Some(skip_quoted(bytes, i + 1, line));
    }
    let raw_start = if bytes[i] == b'r' {
        Some(i + 1)
    } else if bytes[i] == b'b' && bytes.get(i + 1) == Some(&b'r') {
        Some(i + 2)
    } else {
        None
    };
    if let Some(mut j) = raw_start {
        let mut hashes = 0usize;
        while bytes.get(j) == Some(&b'#') {
            hashes += 1;
            j += 1;
        }
        if bytes.get(j) == Some(&b'"') {
            j += 1;
            while j < bytes.len() {
                if bytes[j] == b'\n' {
                    *line += 1;
                }
                if bytes[j] == b'"'
                    && bytes
                        .get(j + 1..j + 1 + hashes)
                        .is_some_and(|slice| slice.iter().all(|b| *b == b'#'))
                {
                    return Some(j + 1 + hashes);
                }
                j += 1;
            }
            return Some(bytes.len());
        }
    }
    None
}

fn skip_quoted(bytes: &[u8], mut i: usize, line: &mut usize) -> usize {
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            *line += 1;
        }
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// 在属性正文里查找 `kind(...)`（含 `cfg_attr(..., kind(...))` 嵌套），若括号内命中 `lint` 则返回括号内参数文本。
fn has_lint_call(attr: &str, kind: &str, lint: &str) -> Option<String> {
    let mut offset = 0;
    while let Some(rel) = attr[offset..].find(kind) {
        let start = offset + rel;
        let before = attr[..start].chars().next_back();
        let after_kind = &attr[start + kind.len()..];
        let trimmed = after_kind.trim_start();
        if before.is_none_or(|ch| !is_ident(ch))
            && let Some(inside) = trimmed.strip_prefix('(')
        {
            let end = matching_paren(inside).unwrap_or(inside.len());
            let args = &inside[..end];
            if contains_word(args, lint) {
                return Some(args.to_owned());
            }
        }
        offset = start + kind.len();
    }
    None
}

fn has_non_empty_reason(args: &str) -> bool {
    let mut offset = 0;
    while let Some(rel) = args[offset..].find("reason") {
        let start = offset + rel;
        let before = args[..start].chars().next_back();
        let after = &args[start + "reason".len()..];
        if before.is_none_or(|ch| !is_ident(ch))
            && let Some(value) = after.trim_start().strip_prefix('=')
            && let Some(text) = extract_string_literal(value.trim_start())
        {
            return !text.trim().is_empty();
        }
        offset = start + "reason".len();
    }
    false
}

fn extract_string_literal(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.first() == Some(&b'"') {
        let mut out = String::new();
        let mut i = 1;
        let mut escaped = false;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                out.push(b as char);
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                return Some(out);
            } else {
                out.push(b as char);
            }
            i += 1;
        }
        return None;
    }
    if bytes.first() == Some(&b'r') {
        let mut hashes = 0usize;
        let mut i = 1;
        while bytes.get(i) == Some(&b'#') {
            hashes += 1;
            i += 1;
        }
        if bytes.get(i) == Some(&b'"') {
            let content_start = i + 1;
            let end_marker = format!("\"{}", "#".repeat(hashes));
            let rest = &text[content_start..];
            let end = rest.find(&end_marker)?;
            return Some(rest[..end].to_owned());
        }
    }
    None
}

fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in text.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        before.is_none_or(|ch| !is_ident(ch)) && after.is_none_or(|ch| !is_ident(ch))
    })
}

fn is_ident(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}
