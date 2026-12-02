//! 拼出一个 PHP 源文件：`RpcException`、客户端类与全部类型，每个对外 procedure 一个方法。

use crate::rpc_php::names::{class_problem, doc_block, is_identifier, literal, member, pascal};
use crate::rpc_php::shape::Shape;
use crate::rpc_php::types::Types;
use kxed_runtime::procedure::description::{is_unit, DescribedProcedure, ProcedureDescription};
use serde_json::Value;
use std::collections::BTreeMap;

const RUNTIME: &str = include_str!("runtime.php");

const IMPORTS: &[&str] = &[
    "Psr\\Http\\Client\\ClientExceptionInterface",
    "Psr\\Http\\Client\\ClientInterface",
    "Psr\\Http\\Message\\RequestFactoryInterface",
    "Psr\\Http\\Message\\ResponseInterface",
    "Psr\\Http\\Message\\StreamFactoryInterface",
];

/// `namespace` 为空时写在全局命名空间；`class` 是文件名去掉 `.php`。
pub fn generate(server: &Value, namespace: Option<&str>, class: &str) -> Result<String, String> {
    if let Some(problem) = class_problem(class, "") {
        return Err(format!("{problem}; name the output file like KxedRpc.php"));
    }
    if let Some(namespace) = namespace.filter(|namespace| !namespace.split('\\').all(is_identifier))
    {
        return Err(format!("`{namespace}` is not a PHP namespace"));
    }
    let description = ProcedureDescription::read(&[server])?;
    let idempotent = idempotent_by_name(server);
    let mut types = Types::new(&description.types, class);
    types.declare_named()?;
    let methods = methods(&description.procedures, &mut types)?;
    let procedures_const = procedures_const(&description.procedures, &idempotent);
    let mut out = format!("<?php\n\n// 由 `./app rpc php` 生成（api_version {}），不要手改：描述变化后重新生成，`--check` 核对两者一致。\n\ndeclare(strict_types=1);\n\n", description.api_version);
    if let Some(namespace) = namespace {
        out.push_str(&format!("namespace {namespace};\n\n"));
    }
    for import in IMPORTS {
        out.push_str(&format!("use {import};\n"));
    }
    out.push('\n');
    out.push_str(
        &RUNTIME
            .replace("KxedRpc", class)
            .replace("__API_VERSION__", &description.api_version.to_string())
            .replace("__PROCEDURES__", &procedures_const),
    );
    for method in methods {
        out.push('\n');
        out.push_str(&method);
    }
    out.push_str("}\n");
    for declaration in types.declarations.values().filter(|text| !text.is_empty()) {
        out.push('\n');
        out.push_str(declaration);
    }
    Ok(out)
}

fn methods(
    procedures: &[DescribedProcedure],
    types: &mut Types<'_>,
) -> Result<Vec<String>, String> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    let mut out = Vec::new();
    for procedure in procedures {
        let method = member(&procedure.name);
        if let Some(other) = seen.insert(method.to_ascii_lowercase(), &procedure.name) {
            return Err(format!("procedures `{other}` and `{}` both become the PHP method `{method}`; rename one of them", procedure.name));
        }
        let base = pascal(&procedure.name);
        let input = if is_unit(&procedure.input) {
            None
        } else {
            Some(types.shape(&procedure.input, &format!("{base}Input"))?)
        };
        let output = if is_unit(&procedure.output) {
            None
        } else {
            let context = format!("{base}{}", if procedure.stream { "Item" } else { "Output" });
            Some(types.shape(&procedure.output, &context)?)
        };
        let name = literal(&procedure.name);
        let (parameter, argument) = match &input {
            Some(shape) => (
                format!("{} $input, array $headers = []", shape.native()),
                shape.encode("$input"),
            ),
            None => ("array $headers = []".to_owned(), "null".to_owned()),
        };
        let mut tags = Vec::new();
        if let Some(shape) = input.as_ref().filter(|shape| shape.needs_doc()) {
            tags.push(format!("@param {} $input", shape.doc()));
        }
        tags.push("@param array<string, string> $headers".to_owned());
        let (returns, body) = match (&output, procedure.stream) {
            (_, true) => {
                let item = output
                    .as_ref()
                    .map_or_else(|| "mixed".to_owned(), Shape::doc);
                let each = output
                    .as_ref()
                    .map_or_else(|| "$item".to_owned(), |shape| shape.decode("$item"));
                tags.push(format!("@return \\Generator<int, {item}>"));
                ("\\Generator".to_owned(), format!("        foreach ($this->stream({name}, {argument}, $headers) as $item) {{\n            yield {each};\n        }}\n"))
            }
            (None, false) => (
                "void".to_owned(),
                format!("        $this->call({name}, {argument}, $headers);\n"),
            ),
            (Some(shape), false) => {
                if shape.needs_doc() {
                    tags.push(format!("@return {}", shape.doc()));
                }
                let call = format!("$this->call({name}, {argument}, $headers)");
                let body = match shape.decode("$value").as_str() {
                    "$value" => format!("        return {call};\n"),
                    decoded => format!("        $value = {call};\n        return {decoded};\n"),
                };
                (shape.native(), body)
            }
        };
        let mut text = procedure.description.trim().to_owned();
        for tag in tags {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&tag);
        }
        out.push(format!(
            "{}    public function {method}({parameter}): {returns}\n    {{\n{body}    }}\n",
            doc_block(&text, "    ")
        ));
    }
    Ok(out)
}

fn procedures_const(
    procedures: &[DescribedProcedure],
    idempotent: &BTreeMap<String, bool>,
) -> String {
    let mut out = String::from(
        "\n    /** @var array<string, array{kind: string, stream: bool, idempotent: bool}> */\n    public const PROCEDURES = [\n",
    );
    for procedure in procedures {
        let is_idempotent = idempotent
            .get(&procedure.name)
            .copied()
            .unwrap_or(procedure.kind != kxed_runtime::procedure::ProcedureKind::Mutation);
        out.push_str(&format!(
            "        {} => ['kind' => {}, 'stream' => {}, 'idempotent' => {}],\n",
            literal(&procedure.name),
            literal(procedure.kind.as_str()),
            procedure.stream,
            is_idempotent
        ));
    }
    out.push_str("    ];\n");
    out
}

fn idempotent_by_name(document: &Value) -> BTreeMap<String, bool> {
    let mut map = BTreeMap::new();
    let Some(listed) = document.get("procedures").and_then(Value::as_array) else {
        return map;
    };
    for entry in listed {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        let default_idempotent = entry.get("kind").and_then(Value::as_str) != Some("mutation");
        let idempotent = entry
            .get("idempotent")
            .and_then(Value::as_bool)
            .unwrap_or(default_idempotent);
        map.insert(name.to_owned(), idempotent);
    }
    map
}
