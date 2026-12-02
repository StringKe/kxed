//! Java 标识符：字段名避开关键字，命名类型避开生成物自带的类型名；切词与文档块写法在 `kxed-runtime::procedure::codegen`。

use kxed_runtime::procedure::codegen::camel_case;
pub use kxed_runtime::procedure::codegen::{
    doc_block as javadoc, one_line, pascal_case as pascal, upper_snake as constant,
};

/// 生成物里已经占用的类型名，命名类型不能与它们同名。
pub const RESERVED: &[&str] = &[
    "ProcedureInfo",
    "CallOptions",
    "RpcException",
    "RpcResponse",
    "HttpTransport",
    "FrameSubscription",
    "Object",
    "String",
    "Map",
    "List",
    "Long",
    "Integer",
    "Double",
    "Boolean",
    "Void",
    "JsonNode",
    "TypeReference",
    "Flow",
    "URI",
    "Supplier",
    "InputStream",
];

const KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "true",
    "false",
    "null",
    "record",
    "sealed",
    "permits",
    "var",
    "yield",
];

/// `shop_id` 写成 `shopId`，关键字后加下划线。
pub fn member(name: &str) -> String {
    let mut out = camel_case(name);
    if KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

pub fn with_params(description: &str, params: &[(String, String)]) -> String {
    let mut lines: Vec<String> = description.lines().map(str::to_owned).collect();
    lines.extend(
        params
            .iter()
            .map(|(name, text)| format!("@param {name} {text}")),
    );
    lines.join("\n")
}
