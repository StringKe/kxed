use anyhow::{bail, Result};
use serde_yaml_ng::Value;
use std::collections::HashMap;

pub(crate) fn contract(condition: bool, message: impl Into<String>) -> Result<()> {
    if !condition {
        bail!(message.into());
    }
    Ok(())
}

pub(crate) fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(value, |current, segment| current.get(*segment))
}

pub(crate) fn text<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    at(value, path).and_then(Value::as_str)
}

pub(crate) fn integer(value: &Value, path: &[&str]) -> Option<i64> {
    at(value, path).and_then(Value::as_i64)
}

pub(crate) fn boolean(value: &Value, path: &[&str]) -> Option<bool> {
    at(value, path).and_then(Value::as_bool)
}

pub(crate) fn sequence<'a>(
    value: &'a Value,
    path: &[&str],
    description: &str,
) -> Result<&'a [Value]> {
    match at(value, path).and_then(Value::as_sequence) {
        Some(items) => Ok(items),
        None => bail!("{description} must be a sequence"),
    }
}

pub(crate) fn sequence_or_empty<'a>(
    value: &'a Value,
    key: &str,
    description: &str,
) -> Result<&'a [Value]> {
    match value.get(key) {
        None => Ok(&[]),
        Some(item) => item
            .as_sequence()
            .map(Vec::as_slice)
            .ok_or_else(|| anyhow::anyhow!("{description} must be a sequence")),
    }
}

pub(crate) fn resources<'a>(documents: &'a [Value], kind: &str) -> Vec<&'a Value> {
    documents
        .iter()
        .filter(|document| text(document, &["kind"]) == Some(kind))
        .collect()
}

pub(crate) fn one<'a>(documents: &'a [Value], kind: &str, name: &str) -> Result<&'a Value> {
    let matches: Vec<_> = documents
        .iter()
        .filter(|document| {
            text(document, &["kind"]) == Some(kind)
                && text(document, &["metadata", "name"]) == Some(name)
        })
        .collect();
    if matches.len() != 1 {
        bail!("expected exactly one {kind}/{name}, got {}", matches.len());
    }
    Ok(matches[0])
}

pub(crate) fn keyed_by<'a>(
    items: &'a [Value],
    key: &str,
    description: &str,
) -> Result<HashMap<&'a str, &'a Value>> {
    let mut result = HashMap::new();
    for item in items {
        let name = text(item, &[key])
            .ok_or_else(|| anyhow::anyhow!("{description} entry must have string {key}"))?;
        result.insert(name, item);
    }
    Ok(result)
}

pub(crate) fn resource_names(documents: &[Value], kind: &str) -> Result<Vec<String>> {
    let mut names = resources(documents, kind)
        .into_iter()
        .map(|document| {
            text(document, &["metadata", "name"])
                .map(str::to_owned)
                .ok_or_else(|| anyhow::anyhow!("{kind} must have metadata.name"))
        })
        .collect::<Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

pub(crate) fn display_name(document: &Value) -> &str {
    text(document, &["metadata", "name"]).unwrap_or("")
}

pub(crate) fn first<'a>(value: &'a Value, path: &[&str], description: &str) -> Result<&'a Value> {
    sequence(value, path, description)?
        .first()
        .ok_or_else(|| anyhow::anyhow!("{description} must not be empty"))
}
