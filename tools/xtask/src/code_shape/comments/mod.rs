use std::path::Path;
mod lua;

const C_STYLE_SUFFIXES: &[&str] = &[
    "c", "cc", "cpp", "css", "cjs", "cts", "go", "h", "hpp", "java", "js", "jsx", "kt", "less",
    "mjs", "mts", "rs", "scss", "swift", "ts", "tsx",
];
const HASH_STYLE_SUFFIXES: &[&str] = &[
    "conf", "env", "py", "rb", "service", "sh", "toml", "yaml", "yml",
];
const HASH_STYLE_NAMES: &[&str] = &[
    ".dockerignore",
    "Caddyfile",
    "Containerfile",
    "Dockerfile",
    "Justfile",
    "Makefile",
];

pub fn failures(path: &Path, lines: &[&str], limit: usize) -> Vec<String> {
    let style = style(path);
    let mut failures = Vec::new();
    let mut start = 0;
    let mut length = 0;
    let mut block_depth = 0;
    let mut doc_fence = false;
    let rust = path.extension().and_then(|value| value.to_str()) == Some("rs");
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        if rust && block_depth == 0 && fenced_doc_line(line, &mut doc_fence) {
            continue;
        }
        let shebang = number == 1 && line.trim_start().starts_with("#!");
        let is_comment = match style {
            Style::C => {
                let (found, depth) = c_style_line(line, block_depth);
                block_depth = depth;
                found
            }
            Style::Hash if !shebang => hash_style_line(line),
            Style::Lua => {
                let (found, depth) = lua::line(line, block_depth);
                block_depth = depth;
                found
            }
            _ => false,
        };
        if is_comment {
            if length == 0 {
                start = number;
            }
            length += 1;
        } else {
            record(path, start, length, limit, &mut failures);
            start = 0;
            length = 0;
        }
    }
    record(path, start, length, limit, &mut failures);
    if block_depth > 0 {
        failures.push(format!(
            "{}:{}: unterminated block comment",
            path.display(),
            start
        ));
    }
    failures
}

/// rustdoc 示例是可编译代码而不是散文，不占注释预算；围栏外的散文行仍按同一块累计。
fn fenced_doc_line(line: &str, in_fence: &mut bool) -> bool {
    let trimmed = line.trim_start();
    let Some(body) = trimmed
        .strip_prefix("///")
        .or_else(|| trimmed.strip_prefix("//!"))
    else {
        *in_fence = false;
        return false;
    };
    if body.trim_start().starts_with("```") {
        *in_fence = !*in_fence;
        return true;
    }
    *in_fence
}

fn record(path: &Path, start: usize, length: usize, limit: usize, output: &mut Vec<String>) {
    if length > limit {
        output.push(format!(
            "{}:{start}: comment block has {length} lines",
            path.display()
        ));
    }
}

#[derive(Clone, Copy)]
enum Style {
    C,
    Hash,
    Lua,
    None,
}

fn style(path: &Path) -> Style {
    let extension = path.extension().and_then(|value| value.to_str());
    if extension == Some("lua") {
        return Style::Lua;
    }
    if extension.is_some_and(|value| C_STYLE_SUFFIXES.contains(&value)) {
        return Style::C;
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if extension.is_some_and(|value| HASH_STYLE_SUFFIXES.contains(&value))
        || HASH_STYLE_NAMES.contains(&name)
        || name.starts_with("Containerfile.")
        || name.starts_with("Dockerfile.")
        || extension.is_none()
    {
        return Style::Hash;
    }
    Style::None
}

fn skip_quoted(line: &[u8], start: usize) -> Option<usize> {
    let quote = line[start];
    let mut escaped = false;
    for (index, byte) in line.iter().enumerate().skip(start + 1) {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == quote {
            return Some(index + 1);
        }
    }
    None
}

fn c_style_line(line: &str, mut depth: usize) -> (bool, usize) {
    let bytes = line.as_bytes();
    let mut found = depth > 0;
    let mut index = 0;
    while index < bytes.len() {
        if depth > 0 {
            if bytes[index..].starts_with(b"/*") {
                depth += 1;
                index += 2;
            } else if bytes[index..].starts_with(b"*/") {
                depth -= 1;
                index += 2;
            } else {
                index += 1;
            }
        } else if bytes[index..].starts_with(b"//") {
            return (true, depth);
        } else if bytes[index..].starts_with(b"/*") {
            found = true;
            depth = 1;
            index += 2;
        } else if matches!(bytes[index], b'\"' | b'\'' | b'`') {
            index = skip_quoted(bytes, index).unwrap_or(bytes.len());
        } else {
            index += 1;
        }
    }
    (found, depth)
}

fn hash_style_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if matches!(bytes[index], b'\"' | b'\'' | b'`') {
            index = skip_quoted(bytes, index).unwrap_or(bytes.len());
        } else if bytes[index] == b'#' {
            return true;
        } else {
            index += 1;
        }
    }
    false
}
