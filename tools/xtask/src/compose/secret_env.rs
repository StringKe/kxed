//! 密钥环境变量的来源：compose 文件、`env_file` 与 project 目录的 `.env` 都会进插值后的模型，只有运行者环境不随仓库提交；插值后的模型分不出取值来自哪里，所以按未插值的模型核对写法，再对照两份模型找出 `env_file` 或 `.env` 带进来的键：运行者环境里的密钥在渲染前已剔除，未插值为空而插值后非空的取值只能来自文件。

use super::contract;
use crate::support;
use crate::support::config_layer::{MESH_SECRETS, RUNTIME_SECRETS};
use anyhow::Result;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

pub(super) fn keys() -> impl Iterator<Item = &'static str> {
    RUNTIME_SECRETS.into_iter().chain(MESH_SECRETS)
}

/// `tracked_dotenv` 是 project 目录里入库 `.env` 写了非空取值的变量名。
pub(super) fn validate(
    label: &str,
    model: &Value,
    raw: &Value,
    tracked_dotenv: &BTreeSet<String>,
) -> Result<()> {
    for (name, service) in services(raw) {
        let written = environment(service);
        let rendered = service_environment(model, name);
        for key in keys() {
            let Some(value) = written.get(key) else {
                continue;
            };
            contract(
                value.is_empty() || interpolated_without_default(value),
                format!(
                    "{label}/{name} must leave {key} empty or interpolate it with ${{...}}, a literal key would be committed"
                ),
            )?;
            contract(
                !value.is_empty() || rendered.get(key).is_none_or(|value| value.is_empty()),
                format!(
                    "{label}/{name} passes {key} through without a value, yet the rendered model sets it; the key would come from a .env or env_file next to the compose project, not the runtime environment"
                ),
            )?;
            if let Some((variable, _)) = interpolation(value) {
                contract(
                    !tracked_dotenv.contains(variable),
                    format!(
                        "{label}/{name} interpolates {key} from a committed .env that sets {variable}; the key must come from the runtime environment"
                    ),
                )?;
            }
        }
    }
    for (name, service) in services(model) {
        let rendered = environment(service);
        let written = service_environment(raw, name);
        for key in keys().filter(|key| rendered.contains_key(key)) {
            contract(
                written.contains_key(key),
                format!(
                    "{label}/{name} receives {key} from an env_file; the key must come from the runtime environment, not a file next to the compose project"
                ),
            )?;
        }
    }
    Ok(())
}

/// compose 只读第一个 `-f` 文件所在目录的 `.env`；未入库的文件属于运行者本机，不算提交的取值。
pub(super) fn tracked_dotenv(root: &Path, first_file: &str) -> Result<BTreeSet<String>> {
    let path = root
        .join(first_file)
        .parent()
        .map(|directory| directory.join(".env"))
        .unwrap_or_default();
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let listed = support::output(
        Command::new("git")
            .args(["ls-files", "-z", "--"])
            .arg(&path)
            .current_dir(root),
    )?;
    if listed.stdout.is_empty() {
        return Ok(BTreeSet::new());
    }
    Ok(assigned_names(&std::fs::read_to_string(&path)?))
}

fn assigned_names(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("export ").unwrap_or(line).split_once('='))
        .filter(|(_, value)| !value.trim().trim_matches(['"', '\'']).is_empty())
        .map(|(name, _)| name.trim().to_owned())
        .collect()
}

fn services(model: &Value) -> impl Iterator<Item = (&String, &Value)> {
    model
        .get("services")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}

fn service_environment<'a>(model: &'a Value, name: &str) -> BTreeMap<&'a str, &'a str> {
    model
        .get("services")
        .and_then(|services| services.get(name))
        .map(environment)
        .unwrap_or_default()
}

/// 数组写法里不带 `=` 的条目与映射写法的 `null` 都表示从运行者环境透传，按空值处理。
fn environment(service: &Value) -> BTreeMap<&str, &str> {
    match service.get("environment") {
        Some(Value::Object(env)) => env
            .iter()
            .map(|(key, value)| {
                let value = match value {
                    Value::Null => "",
                    Value::String(value) => value.as_str(),
                    _ => "?",
                };
                (key.as_str(), value)
            })
            .collect(),
        Some(Value::Array(entries)) => entries
            .iter()
            .filter_map(Value::as_str)
            .map(|entry| entry.split_once('=').unwrap_or((entry, "")))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// 整个取值是一个 `${NAME<modifier>}` 时返回变量名与修饰部分。
fn interpolation(value: &str) -> Option<(&str, &str)> {
    let inner = value.strip_prefix("${")?.strip_suffix('}')?;
    let name_end = inner
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(inner.len());
    let (name, modifier) = inner.split_at(name_end);
    (!name.is_empty() && !modifier.contains(['$', '{', '}'])).then_some((name, modifier))
}

/// `${NAME:-default}` 的默认值同样是写进仓库的字面值，只放行空默认值与 `?` 报错形式。
fn interpolated_without_default(value: &str) -> bool {
    interpolation(value).is_some_and(|(_, modifier)| {
        matches!(modifier, "" | "-" | ":-")
            || modifier.starts_with('?')
            || modifier.starts_with(":?")
    })
}
