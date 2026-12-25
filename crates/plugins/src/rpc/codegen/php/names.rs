//! PHP 标识符：类名不分大小写，不能是保留字，也不能与生成物自带的类同名；属性名只避开 `$this`。

use kxed_runtime::procedure::codegen::{camel_case, upper_snake};
pub use kxed_runtime::procedure::codegen::{doc_block, one_line, pascal_case as pascal};

/// 生成物里已经占用的类名（小写比较）。
const TAKEN: &[&str] = &["rpcexception"];

/// 不能作类名的保留字与内置类型名（小写）。
const RESERVED: &[&str] = &[
    "abstract",
    "and",
    "array",
    "as",
    "bool",
    "break",
    "callable",
    "case",
    "catch",
    "class",
    "clone",
    "const",
    "continue",
    "declare",
    "default",
    "do",
    "echo",
    "else",
    "elseif",
    "empty",
    "enddeclare",
    "endfor",
    "endforeach",
    "endif",
    "endswitch",
    "endwhile",
    "enum",
    "eval",
    "exit",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "foreach",
    "function",
    "global",
    "goto",
    "if",
    "implements",
    "include",
    "include_once",
    "instanceof",
    "insteadof",
    "int",
    "interface",
    "isset",
    "iterable",
    "list",
    "match",
    "mixed",
    "namespace",
    "never",
    "new",
    "null",
    "object",
    "or",
    "parent",
    "print",
    "private",
    "protected",
    "public",
    "readonly",
    "require",
    "require_once",
    "return",
    "self",
    "static",
    "string",
    "switch",
    "throw",
    "trait",
    "true",
    "try",
    "unset",
    "use",
    "var",
    "void",
    "while",
    "xor",
    "yield",
];

pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_')
}

/// 类名合法时返回 `None`，否则给出原因。
pub fn class_problem(name: &str, client: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if !is_identifier(name) {
        Some(format!("`{name}` is not a PHP class name"))
    } else if RESERVED.contains(&lower.as_str()) {
        Some(format!(
            "type `{name}` is a reserved word in PHP; rename it with #[schema(as = ..)]"
        ))
    } else if TAKEN.contains(&lower.as_str()) || lower == client.to_ascii_lowercase() {
        Some(format!(
            "type `{name}` clashes with a class of the generated client; rename it with #[schema(as = ..)]"
        ))
    } else {
        None
    }
}

/// `shop_id` 写成 `shopId`；`this` 不能作构造参数名，加下划线。
pub fn member(name: &str) -> String {
    let mut out = camel_case(name);
    if out == "this" {
        out.push('_');
    }
    out
}

/// enum case 名；`CLASS` 与 `::class` 冲突，加下划线。
pub fn case_name(value: &str) -> String {
    let mut out = upper_snake(value);
    if out == "CLASS" {
        out.push('_');
    }
    out
}

/// 单引号 PHP 字符串字面量。
pub fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}
