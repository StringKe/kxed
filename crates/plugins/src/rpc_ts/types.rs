//! 规范化后的 JSON Schema 到 TS 类型。只认 core `procedure::schema` 输出的形态：`$ref` 指向命名类型，可空是 `type: [x, "null"]` 或 `oneOf: [<引用>, null]`，内部标签 enum 是带 `discriminator` 的 `oneOf`，TS 的联合类型直接按标签收窄。

use kxed_runtime::procedure::description::is_wide_int64;
use serde_json::{Map, Value};

/// `u64`、`i64` 在 TS 是 `number`，超过 2^53 的值会丢精度；字段上带这条说明。
const INT64_NOTE: &str = "int64：超过 2^53 的值在 JS 里会丢精度";

pub fn type_of(schema: &Value, indent: usize) -> String {
    let Value::Object(entries) = schema else {
        return "unknown".to_owned();
    };
    if let Some(reference) = entries.get("$ref").and_then(Value::as_str) {
        return reference.rsplit('/').next().unwrap_or("unknown").to_owned();
    }
    if let Some(literal) = entries.get("const") {
        return literal.to_string();
    }
    if let Some(Value::Array(values)) = entries.get("enum") {
        let literals: Vec<String> = values.iter().map(Value::to_string).collect();
        return if literals.is_empty() {
            "never".to_owned()
        } else {
            literals.join(" | ")
        };
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(Value::Array(variants)) = entries.get(key) {
            return join(
                variants.iter().map(|variant| type_of(variant, indent)),
                " | ",
            );
        }
    }
    if let Some(Value::Array(parts)) = entries.get("allOf") {
        return join(parts.iter().map(|part| type_of(part, indent)), " & ");
    }
    let kinds: Vec<&str> = match entries.get("type") {
        Some(Value::String(kind)) => vec![kind.as_str()],
        Some(Value::Array(kinds)) => kinds.iter().filter_map(Value::as_str).collect(),
        _ if entries.contains_key("properties") => vec!["object"],
        _ => return "unknown".to_owned(),
    };
    join(
        kinds
            .into_iter()
            .map(|kind| primitive(kind, entries, indent)),
        " | ",
    )
}

/// 联合与交叉的成员里有联合时加括号，免得 `A | B & C` 改变含义。
fn join(parts: impl Iterator<Item = String>, separator: &str) -> String {
    let mut parts: Vec<String> = parts
        .map(|part| {
            if separator == " & " && part.contains(" | ") {
                format!("({part})")
            } else {
                part
            }
        })
        .collect();
    parts.dedup();
    if parts.is_empty() {
        return "unknown".to_owned();
    }
    parts.join(separator)
}

fn primitive(kind: &str, entries: &Map<String, Value>, indent: usize) -> String {
    match kind {
        "string" => "string".to_owned(),
        "integer" | "number" => "number".to_owned(),
        "boolean" => "boolean".to_owned(),
        "null" => "null".to_owned(),
        "array" => array(entries, indent),
        "object" => object(entries, indent),
        _ => "unknown".to_owned(),
    }
}

fn array(entries: &Map<String, Value>, indent: usize) -> String {
    if let Some(Value::Array(prefix)) = entries.get("prefixItems") {
        return format!(
            "[{}]",
            prefix
                .iter()
                .map(|item| type_of(item, indent))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let item = entries
        .get("items")
        .map(|items| type_of(items, indent))
        .unwrap_or_else(|| "unknown".to_owned());
    format!("Array<{item}>")
}

fn object(entries: &Map<String, Value>, indent: usize) -> String {
    let rest = match entries.get("additionalProperties") {
        Some(Value::Object(schema)) => Some(type_of(&Value::Object(schema.clone()), indent)),
        Some(Value::Bool(true)) => Some("unknown".to_owned()),
        _ => None,
    };
    let properties = entries
        .get("properties")
        .and_then(Value::as_object)
        .filter(|properties| !properties.is_empty());
    let Some(properties) = properties else {
        return format!(
            "Record<string, {}>",
            rest.unwrap_or_else(|| "unknown".to_owned())
        );
    };
    let required: Vec<&str> = entries
        .get("required")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let pad = "  ".repeat(indent + 1);
    let mut lines = vec!["{".to_owned()];
    for (name, schema) in properties {
        if let Some(doc) = doc_comment(schema, &pad) {
            lines.push(doc);
        }
        let optional = if required.contains(&name.as_str()) {
            ""
        } else {
            "?"
        };
        lines.push(format!(
            "{pad}{}{optional}: {}",
            key(name),
            type_of(schema, indent + 1)
        ));
    }
    if rest.is_some() {
        lines.push(format!("{pad}[key: string]: unknown"));
    }
    lines.push(format!("{}}}", "  ".repeat(indent)));
    lines.join("\n")
}

/// 属性名不是合法 JS 标识符时加引号。
fn key(name: &str) -> String {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
        && chars.all(|rest| rest.is_ascii_alphanumeric() || rest == '_' || rest == '$');
    if valid {
        name.to_owned()
    } else {
        Value::String(name.to_owned()).to_string()
    }
}

/// 字段的 `description` 与 int64 说明合成一段 JSDoc；两者都没有时不写。
pub fn doc_comment(schema: &Value, pad: &str) -> Option<String> {
    let mut notes = Vec::new();
    if let Some(description) = schema
        .get("description")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
    {
        notes.push(description.trim().to_owned());
    }
    if is_wide_int64(schema) {
        notes.push(INT64_NOTE.to_owned());
    }
    jsdoc(&notes.join("\n"), pad)
}

pub fn jsdoc(text: &str, pad: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    match lines.as_slice() {
        [] => None,
        [line] => Some(format!("{pad}/** {} */", line.replace("*/", "* /"))),
        lines => {
            let mut out = vec![format!("{pad}/**")];
            out.extend(lines.iter().map(|line| {
                format!("{pad} * {}", line.replace("*/", "* /"))
                    .trim_end()
                    .to_owned()
            }));
            out.push(format!("{pad} */"));
            Some(out.join("\n"))
        }
    }
}
