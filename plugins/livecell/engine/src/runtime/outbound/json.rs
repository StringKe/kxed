use super::RuntimeError;
use crate::{
    MAX_BROWSER_JSON_ARRAY_ITEMS, MAX_BROWSER_JSON_DEPTH, MAX_BROWSER_JSON_NODES,
    MAX_BROWSER_JSON_OBJECT_PROPERTIES, MAX_BROWSER_JSON_STRING_BYTES,
};
use serde::Serialize;
use serde_json::Value;
use std::io::{self, Write};

#[derive(Default)]
pub(super) struct JsonBudget {
    pub(super) nodes: usize,
}

impl JsonBudget {
    pub(super) fn node(&mut self, depth: usize) -> Result<(), RuntimeError> {
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > MAX_BROWSER_JSON_NODES {
            return limit("json nodes", MAX_BROWSER_JSON_NODES);
        }
        if depth > MAX_BROWSER_JSON_DEPTH {
            return limit("json depth", MAX_BROWSER_JSON_DEPTH);
        }
        Ok(())
    }

    pub(super) fn field(
        &mut self,
        value: &str,
        depth: usize,
        maximum: usize,
        allow_empty: bool,
        field: &'static str,
    ) -> Result<(), RuntimeError> {
        self.node(depth)?;
        check_text(value, maximum, allow_empty, field)
    }

    pub(super) fn json(&mut self, root: &Value, depth: usize) -> Result<(), RuntimeError> {
        let mut pending = vec![(root, depth)];
        while let Some((value, depth)) = pending.pop() {
            self.node(depth)?;
            match value {
                Value::String(value) => {
                    check_text(value, MAX_BROWSER_JSON_STRING_BYTES, true, "json string")?;
                }
                Value::Array(values) => {
                    check_len(
                        values.len(),
                        MAX_BROWSER_JSON_ARRAY_ITEMS,
                        "json array items",
                    )?;
                    pending.extend(values.iter().rev().map(|value| (value, depth + 1)));
                }
                Value::Object(values) => {
                    check_len(
                        values.len(),
                        MAX_BROWSER_JSON_OBJECT_PROPERTIES,
                        "json object properties",
                    )?;
                    for (key, value) in values.iter().rev() {
                        if ["__proto__", "constructor", "prototype"].contains(&key.as_str()) {
                            return invalid("json prototype pollution key");
                        }
                        check_text(key, MAX_BROWSER_JSON_STRING_BYTES, true, "json object key")?;
                        pending.push((value, depth + 1));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

pub(super) fn check_text(
    value: &str,
    maximum: usize,
    allow_empty: bool,
    field: &'static str,
) -> Result<(), RuntimeError> {
    if !allow_empty && value.is_empty() {
        return invalid(field);
    }
    check_len(value.len(), maximum, field)
}

pub(super) fn check_len(
    actual: usize,
    maximum: usize,
    resource: &'static str,
) -> Result<(), RuntimeError> {
    if actual > maximum {
        return limit(resource, maximum);
    }
    Ok(())
}

pub(super) fn invalid<T>(field: &'static str) -> Result<T, RuntimeError> {
    Err(RuntimeError::InvalidResponse(field))
}

pub(super) fn limit<T>(resource: &'static str, limit: usize) -> Result<T, RuntimeError> {
    Err(RuntimeError::ResourceLimit { resource, limit })
}

pub(super) fn serialized_len<T: Serialize + ?Sized>(
    value: &T,
    maximum: usize,
    resource: &'static str,
) -> Result<usize, RuntimeError> {
    let mut writer = LimitedWriter {
        written: 0,
        maximum,
        exceeded: false,
    };
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => Ok(writer.written),
        Err(_) if writer.exceeded => limit(resource, maximum),
        Err(error) => Err(RuntimeError::Serialization(error.to_string())),
    }
}

struct LimitedWriter {
    written: usize,
    maximum: usize,
    exceeded: bool,
}

impl Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self
            .written
            .checked_add(bytes.len())
            .is_none_or(|total| total > self.maximum)
        {
            self.exceeded = true;
            return Err(io::Error::other(
                "Livecell serialized output limit exceeded",
            ));
        }
        self.written += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
