//! 客户端生成器读的描述文件：`./app rpc describe` 的输出，桌面端另有一份时合并。TS、Java、PHP 生成器共用这一份读取与 schema 形态判断。

mod shapes;

pub use shapes::{
    is_unit, is_wide_int64, merge_all_of, ref_name, split_nullable, string_enum, tagged_union,
    Variant,
};

use super::ProcedureKind;
use kxed_core::command::{usage_error, Output};
use kxed_core::AppErr;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// 生成一个方法需要的全部信息；`input` 与 `output` 是规范化后的根 schema，`output` 在流式时是元素的 schema。
#[derive(Clone, Debug, PartialEq)]
pub struct DescribedProcedure {
    pub name: String,
    pub kind: ProcedureKind,
    pub stream: bool,
    pub description: String,
    pub input: Value,
    pub output: Value,
}

#[derive(Debug, Default)]
pub struct ProcedureDescription {
    pub api_version: u64,
    pub procedures: Vec<DescribedProcedure>,
    pub types: BTreeMap<String, Value>,
}

impl ProcedureDescription {
    /// 同名 procedure 或同名类型在几份文件里定义不同时失败，否则合并；`api_version` 取第一份。
    pub fn read(documents: &[&Value]) -> Result<Self, String> {
        let mut description = Self::default();
        let mut by_name: BTreeMap<String, DescribedProcedure> = BTreeMap::new();
        for (index, document) in documents.iter().enumerate() {
            if index == 0 {
                description.api_version =
                    document.get("api_version").and_then(Value::as_u64).ok_or(
                        "the description has no api_version; produce it with ./app rpc describe",
                    )?;
            }
            let listed = document.get("procedures").and_then(Value::as_array).ok_or(
                "the description has no procedures array; produce it with ./app rpc describe",
            )?;
            for entry in listed {
                let procedure = procedure(entry, &mut description.types)?;
                match by_name.get(&procedure.name) {
                    Some(existing) if *existing != procedure => {
                        return Err(format!(
                            "procedure `{}` is described differently in the two files",
                            procedure.name
                        ))
                    }
                    _ => {
                        by_name.insert(procedure.name.clone(), procedure);
                    }
                }
            }
        }
        description.procedures = by_name.into_values().collect();
        Ok(description)
    }
}

fn valid_procedure_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' || byte == b'-'
        })
}

fn valid_type_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && name.len() <= 128
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn procedure(
    entry: &Value,
    types: &mut BTreeMap<String, Value>,
) -> Result<DescribedProcedure, String> {
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .ok_or("a procedure entry has no name")?
        .to_owned();
    if !valid_procedure_name(&name) {
        return Err(format!(
            "procedure `{name}` is not a valid procedure identifier"
        ));
    }
    let kind = match entry.get("kind").and_then(Value::as_str) {
        Some("query") => ProcedureKind::Query,
        Some("mutation") => ProcedureKind::Mutation,
        Some("subscription") => ProcedureKind::Subscription,
        other => return Err(format!("procedure `{name}` has an unknown kind {other:?}")),
    };
    let schema = |key: &str| -> Result<Value, String> {
        let set = entry
            .get(key)
            .ok_or_else(|| format!("procedure `{name}` has no {key} schema"))?;
        if let Some(reason) = set.get("error").and_then(Value::as_str) {
            return Err(format!("procedure `{name}`: {key} schema {reason}"));
        }
        Ok(set.clone())
    };
    let input = schema("input")?;
    let output = schema("output")?;
    for set in [&input, &output] {
        for (type_name, value) in set
            .get("types")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if !valid_type_ident(type_name) {
                return Err(format!(
                    "type `{type_name}` in `{name}` is not a valid ASCII identifier"
                ));
            }
            match types.get(type_name) {
                Some(existing) if existing != value => return Err(format!("type `{type_name}` has two different definitions (seen again in `{name}`); give one of them #[schema(as = ..)]")),
                _ => {
                    types.insert(type_name.clone(), value.clone());
                }
            }
        }
    }
    Ok(DescribedProcedure {
        stream: entry
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        description: entry
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        input: input.get("root").cloned().unwrap_or(Value::Null),
        output: output.get("root").cloned().unwrap_or(Value::Null),
        name,
        kind,
    })
}

/// 读一份描述文件；读不到或不是 JSON 是用法错误（64）。
pub fn read_document(path: &Path) -> Result<Value, AppErr> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| usage_error(format!("cannot read {}: {error}", path.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        usage_error(format!(
            "{} is not a description document: {error}",
            path.display()
        ))
    })
}

/// 生成器的写盘与 `--check`：`--check` 不写文件，内容不同时结果照常输出，命令以 1 退出。`command` 是重新生成的命令名。
pub fn write_or_check(
    out: &Path,
    source: &str,
    check: bool,
    command: &str,
) -> Result<Output, AppErr> {
    if check {
        let current = std::fs::read_to_string(out).unwrap_or_default();
        if current == source {
            return Ok(Output::text(format!("{} is up to date", out.display())));
        }
        return Ok(Output::text(format!(
            "{} differs from the description; run ./app {command} without --check to regenerate it",
            out.display()
        ))
        .failed());
    }
    std::fs::write(out, source)
        .map_err(|error| usage_error(format!("cannot write {}: {error}", out.display())))?;
    Ok(Output::text(format!("wrote {}", out.display())))
}
