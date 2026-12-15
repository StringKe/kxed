use serde_json::Value;
use std::path::Path;

const DEPENDENCY_SECTIONS: &[&str] = &[
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];
const V2_PACKAGES: &[&str] = &["solid-js", "@solidjs/web"];
const JS_TS_EXTENSIONS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "mts", "cjs", "cts"];
const FORBIDDEN_JS_SPECIFIERS: &[(&str, &str)] = &[
    ("solid-js/web", "@solidjs/web"),
    ("solid-js/store", "solid-js"),
    ("vite-plugin-solid", "@solidjs/vite-plugin"),
];

/// 仓库统一强制 SolidJS v2：禁止 v1 依赖、旧 `vite-plugin-solid`、旧 `jsxImportSource` 与旧模块路径回流。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if file_name == "package.json" {
        return package_json_failures(path, lines);
    }
    if is_tsconfig_file(file_name) {
        return tsconfig_failures(path, lines);
    }
    if is_js_or_ts_file(path) {
        return js_ts_failures(path, lines);
    }
    Vec::new()
}

fn is_tsconfig_file(file_name: &str) -> bool {
    file_name.starts_with("tsconfig") && file_name.ends_with(".json")
}

fn is_js_or_ts_file(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| JS_TS_EXTENSIONS.contains(&ext))
}

fn package_json_failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let source = lines.join("\n");
    let root: Value = match serde_json::from_str(&source) {
        Ok(value) => value,
        Err(err) => {
            return vec![format!(
                "{}:1: invalid JSON in package.json: {err}",
                path.display()
            )];
        }
    };
    let mut failures = Vec::new();
    for &section in DEPENDENCY_SECTIONS {
        let Some(deps) = root.get(section).and_then(Value::as_object) else {
            continue;
        };
        if deps.contains_key("vite-plugin-solid") {
            let line = find_json_key_line(lines, section, "vite-plugin-solid");
            failures.push(format!(
                "{}:{line}: {section} forbids `vite-plugin-solid`; use `@solidjs/vite-plugin` for SolidJS v2",
                path.display()
            ));
        }
        for &pkg in V2_PACKAGES {
            let Some(version_value) = deps.get(pkg) else {
                continue;
            };
            let valid = version_value.as_str().is_some_and(is_solid_v2_specifier);
            if !valid {
                let line = find_json_key_line(lines, section, pkg);
                let shown = version_value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| version_value.to_string());
                failures.push(format!(
                    "{}:{line}: {section}.{pkg} version `{shown}` must enforce SolidJS v2 (`^2.`, `~2.`, `>=2.`, or `2.`)",
                    path.display()
                ));
            }
        }
    }
    failures
}

fn is_solid_v2_specifier(spec: &str) -> bool {
    let trimmed = spec.trim();
    !trimmed.is_empty() && trimmed.split("||").all(is_v2_range_branch)
}

fn is_v2_range_branch(branch: &str) -> bool {
    let trimmed = branch.trim();
    let rest = trimmed
        .strip_prefix("^2.")
        .or_else(|| trimmed.strip_prefix("~2."))
        .or_else(|| trimmed.strip_prefix(">=2."))
        .or_else(|| trimmed.strip_prefix("2."));
    rest.is_some_and(|after| after.chars().next().is_some_and(|ch| ch.is_ascii_digit()))
}

fn find_json_key_line(lines: &[&str], section: &str, key: &str) -> usize {
    let section_token = format!("\"{section}\"");
    let key_token = format!("\"{key}\"");
    if let Some(section_idx) = lines.iter().position(|line| line.contains(&section_token)) {
        if let Some(offset) = lines[section_idx..]
            .iter()
            .position(|line| line.contains(&key_token))
        {
            return section_idx + offset + 1;
        }
    }
    lines
        .iter()
        .position(|line| line.contains(&key_token))
        .map_or(1, |idx| idx + 1)
}

fn tsconfig_failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let stripped = strip_comments_by_line(lines, false).join("\n");
    let bytes = stripped.as_bytes();
    let mut pos = 0usize;
    let mut line = 1usize;
    let mut failures = Vec::new();
    while pos < bytes.len() {
        match bytes[pos] {
            b'\n' => {
                line += 1;
                pos += 1;
            }
            b'"' => {
                let key_line = line;
                let Some(key) = read_json_string(&stripped, &mut pos, &mut line) else {
                    break;
                };
                if key != "jsxImportSource" {
                    continue;
                }
                skip_whitespace(bytes, &mut pos, &mut line);
                if bytes.get(pos) != Some(&b':') {
                    continue;
                }
                pos += 1;
                skip_whitespace(bytes, &mut pos, &mut line);
                if bytes.get(pos) != Some(&b'"') {
                    continue;
                }
                let Some(value) = read_json_string(&stripped, &mut pos, &mut line) else {
                    break;
                };
                if value == "solid-js" || value.starts_with("solid-js/") {
                    failures.push(format!(
                        "{}:{key_line}: tsconfig sets `\"jsxImportSource\": \"{value}\"`; SolidJS v2 requires `\"jsxImportSource\": \"@solidjs/web\"`",
                        path.display()
                    ));
                }
            }
            _ => pos += 1,
        }
    }
    failures
}

fn read_json_string<'a>(text: &'a str, pos: &mut usize, line: &mut usize) -> Option<&'a str> {
    let bytes = text.as_bytes();
    if bytes.get(*pos) != Some(&b'"') {
        return None;
    }
    *pos += 1;
    let start = *pos;
    let mut escaped = false;
    while *pos < bytes.len() {
        let byte = bytes[*pos];
        if escaped {
            if byte == b'\n' {
                *line += 1;
            }
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            let content = &text[start..*pos];
            *pos += 1;
            return Some(content);
        } else if byte == b'\n' {
            *line += 1;
        }
        *pos += 1;
    }
    None
}

fn skip_whitespace(bytes: &[u8], pos: &mut usize, line: &mut usize) {
    while *pos < bytes.len() {
        let byte = bytes[*pos];
        if byte == b'\n' {
            *line += 1;
            *pos += 1;
        } else if byte.is_ascii_whitespace() {
            *pos += 1;
        } else {
            break;
        }
    }
}

fn js_ts_failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let stripped = strip_comments_by_line(lines, true);
    let mut failures = Vec::new();
    for (index, code) in stripped.iter().enumerate() {
        let line_number = index + 1;
        for &(forbidden, replacement) in FORBIDDEN_JS_SPECIFIERS {
            if contains_quoted_specifier(code, forbidden) {
                failures.push(format!(
                    "{}:{line_number}: forbids SolidJS 1.x specifier `{forbidden}`; use `{replacement}` for SolidJS v2",
                    path.display()
                ));
            }
        }
    }
    failures
}

fn contains_quoted_specifier(code: &str, specifier: &str) -> bool {
    let bytes = code.as_bytes();
    for (start, _) in code.match_indices(specifier) {
        let Some(&open) = start.checked_sub(1).and_then(|idx| bytes.get(idx)) else {
            continue;
        };
        if open != b'\'' && open != b'"' {
            continue;
        }
        let after = bytes.get(start + specifier.len()).copied();
        if after == Some(open) || after == Some(b'/') {
            return true;
        }
    }
    false
}

/// 剥离 `//` 与 `/* ... */` 注释但保持行数不变，同时保留字符串与模板字面量中的原文。
fn strip_comments_by_line(lines: &[&str], js_strings: bool) -> Vec<String> {
    let mut in_block_comment = false;
    let mut quote: Option<char> = None;
    let mut output = Vec::with_capacity(lines.len());
    for line in lines {
        if quote != Some('`') {
            quote = None;
        }
        let mut out = String::with_capacity(line.len());
        let mut escaped = false;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_block_comment {
                if ch == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    in_block_comment = false;
                    out.push(' ');
                }
            } else if let Some(delim) = quote {
                out.push(ch);
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == delim {
                    quote = None;
                }
            } else if ch == '/' && chars.peek() == Some(&'/') {
                break;
            } else if ch == '/' && chars.peek() == Some(&'*') {
                chars.next();
                in_block_comment = true;
                out.push(' ');
            } else {
                if ch == '"' || (js_strings && (ch == '\'' || ch == '`')) {
                    quote = Some(ch);
                }
                out.push(ch);
            }
        }
        output.push(out);
    }
    output
}
