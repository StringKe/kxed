//! 代码块的语法着色：服务端把源码切成注释、字符串、关键字等记号，输出带 class 的 `<span>`，浏览器不加载高亮脚本。
//! 只认文档里实际出现的语言，别的语言原样转义；着色只为读得快，不求与编译器的词法一致。

mod config;
mod shell;
#[cfg(test)]
mod tests;

use super::slug::escape;
use config::{per_line, toml_line, yaml_line};
use shell::shell;

/// 一门类 C 语言的词法差异。
struct Lang {
    keywords: &'static [&'static str],
    line_comment: &'static str,
    block_comment: bool,
    /// 单引号是字符或生命周期（Rust）还是字符串。
    rust_quote: bool,
    /// Rust 专有：`#[..]` 属性与 `名字!` 宏。
    attributes: bool,
    /// 首字母大写的标识符是类型。
    types: bool,
    /// 后面跟冒号的字符串是键（JSON）。
    keys: bool,
}

const RUST: Lang = Lang {
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
        "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while",
    ],
    line_comment: "//",
    block_comment: true,
    rust_quote: true,
    attributes: true,
    types: true,
    keys: false,
};
const TS: Lang = Lang {
    keywords: &[
        "async",
        "await",
        "break",
        "case",
        "class",
        "const",
        "continue",
        "default",
        "else",
        "export",
        "extends",
        "false",
        "for",
        "from",
        "function",
        "if",
        "import",
        "interface",
        "let",
        "new",
        "null",
        "of",
        "return",
        "static",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "undefined",
        "var",
        "while",
    ],
    line_comment: "//",
    block_comment: true,
    rust_quote: false,
    attributes: false,
    types: true,
    keys: false,
};
const JAVA: Lang = Lang {
    keywords: &[
        "abstract",
        "boolean",
        "break",
        "case",
        "catch",
        "class",
        "else",
        "extends",
        "false",
        "final",
        "for",
        "if",
        "implements",
        "import",
        "int",
        "interface",
        "new",
        "null",
        "package",
        "private",
        "public",
        "return",
        "static",
        "this",
        "throw",
        "throws",
        "true",
        "try",
        "void",
        "while",
    ],
    line_comment: "//",
    block_comment: true,
    rust_quote: false,
    attributes: false,
    types: true,
    keys: false,
};
const SQL: Lang = Lang {
    keywords: &[
        "and", "as", "by", "create", "delete", "from", "group", "in", "insert", "into", "join",
        "key", "not", "null", "on", "or", "order", "primary", "select", "set", "table", "update",
        "values", "where",
    ],
    line_comment: "--",
    block_comment: false,
    rust_quote: false,
    attributes: false,
    types: false,
    keys: false,
};
const JSON: Lang = Lang {
    keywords: &["true", "false", "null"],
    line_comment: "",
    block_comment: false,
    rust_quote: false,
    attributes: false,
    types: false,
    keys: true,
};
/// TOML 与 YAML 的值部分：注释是 `#`，只有布尔与空值是关键字。
const CONFIG: Lang = Lang {
    keywords: &["true", "false", "null"],
    line_comment: "#",
    block_comment: false,
    rust_quote: false,
    attributes: false,
    types: false,
    keys: false,
};

/// 返回转义后的 HTML，语言未知时只转义。
pub fn highlight(language: &str, code: &str) -> String {
    match language {
        "rust" | "rs" => scan(code, &RUST),
        "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" => scan(code, &TS),
        "java" => scan(code, &JAVA),
        "sql" => scan(code, &SQL),
        "json" | "jsonc" => scan(code, &JSON),
        "toml" => per_line(code, toml_line),
        "yaml" | "yml" => per_line(code, yaml_line),
        "bash" | "sh" | "shell" | "zsh" | "console" => shell(code),
        _ => escape(code),
    }
}

fn span(out: &mut String, class: &str, text: &str) {
    out.push_str("<span class=\"tok-");
    out.push_str(class);
    out.push_str("\">");
    out.push_str(&escape(text));
    out.push_str("</span>");
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// 从 `start` 起到不属于 `keep` 的字符为止（不含），返回结束的字节位置。
fn take(code: &str, start: usize, keep: impl Fn(char) -> bool) -> usize {
    code[start..]
        .find(|character| !keep(character))
        .map_or(code.len(), |length| start + length)
}

/// 引号字符串的结束位置：认反斜杠转义，没有闭合时到文本末尾。
fn string_end(code: &str, start: usize, quote: char) -> usize {
    let mut escaped = false;
    for (offset, character) in code[start + 1..].char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if character == quote => return start + 1 + offset + 1,
            _ => {}
        }
    }
    code.len()
}

fn scan(code: &str, lang: &Lang) -> String {
    let mut out = String::with_capacity(code.len() * 2);
    let mut at = 0;
    while at < code.len() {
        let rest = &code[at..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        let end = if !lang.line_comment.is_empty() && rest.starts_with(lang.line_comment) {
            let end = rest.find('\n').map_or(code.len(), |length| at + length);
            span(&mut out, "c", &code[at..end]);
            end
        } else if lang.block_comment && rest.starts_with("/*") {
            let end = rest.find("*/").map_or(code.len(), |length| at + length + 2);
            span(&mut out, "c", &code[at..end]);
            end
        } else if lang.attributes && (rest.starts_with("#[") || rest.starts_with("#![")) {
            let end = attribute_end(code, at);
            span(&mut out, "a", &code[at..end]);
            end
        } else if character == '"' || character == '`' || (character == '\'' && !lang.rust_quote) {
            let end = string_end(code, at, character);
            let key = lang.keys && code[end..].trim_start().starts_with(':');
            span(&mut out, if key { "a" } else { "s" }, &code[at..end]);
            end
        } else if character == '\'' {
            let end = char_literal_end(code, at);
            let class = if code[at..end].ends_with('\'') {
                "s"
            } else {
                "a"
            };
            span(&mut out, class, &code[at..end]);
            end
        } else if character.is_ascii_digit() {
            let end = number_end(code, at);
            span(&mut out, "n", &code[at..end]);
            end
        } else if is_word(character) {
            let end = take(code, at, is_word);
            word(&mut out, &code[at..end], &code[end..], lang);
            end
        } else {
            out.push_str(&escape(&code[at..at + character.len_utf8()]));
            at + character.len_utf8()
        };
        at = end;
    }
    out
}

/// 数字到哪里结束：字母数字与下划线（`0xff`、`10_000u32`）都算，`.` 只在前后都是数字时才算，`1..3` 与 `t.0.run` 里的点不吞。
fn number_end(code: &str, start: usize) -> usize {
    let mut end = start;
    let mut previous = '\0';
    for (offset, character) in code[start..].char_indices() {
        let next = code[start + offset + character.len_utf8()..].chars().next();
        let part = match character {
            '.' => previous.is_ascii_digit() && next.is_some_and(|next| next.is_ascii_digit()),
            other => other.is_ascii_alphanumeric() || other == '_',
        };
        if !part {
            break;
        }
        previous = character;
        end = start + offset + character.len_utf8();
    }
    end
}

/// `#[` 开始的属性到配平的 `]` 为止。
fn attribute_end(code: &str, start: usize) -> usize {
    let mut depth = 0usize;
    for (offset, character) in code[start..].char_indices() {
        match character {
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return start + offset + 1;
                }
            }
            '\n' => return start + offset,
            _ => {}
        }
    }
    code.len()
}

/// `'x'` 与 `'\n'` 是字符字面量，`'a` 是生命周期（到标识符结束）：只有第三个字符是引号才算前者。
fn char_literal_end(code: &str, start: usize) -> usize {
    let mut chars = code[start + 1..].chars();
    match (chars.next(), chars.next()) {
        (Some('\\'), _) => string_end(code, start, '\''),
        (Some(first), Some('\'')) => start + 1 + first.len_utf8() + 1,
        _ => take(code, start + 1, is_word),
    }
}

fn word(out: &mut String, word: &str, after: &str, lang: &Lang) {
    let first = word.chars().next().unwrap_or('a');
    if lang.keywords.contains(&word) {
        span(out, "k", word);
    } else if after.starts_with('!') && !after.starts_with("!=") && lang.attributes {
        span(out, "f", word);
    } else if lang.types && first.is_uppercase() && word.chars().any(char::is_lowercase) {
        span(out, "t", word);
    } else if after.starts_with('(') && !first.is_ascii_digit() {
        span(out, "f", word);
    } else {
        out.push_str(&escape(word));
    }
}
