use crate::procedure::description::{merge_all_of, ref_name, split_nullable};
use crate::procedure::{schema, ProcedureDescriptor};
use serde_json::{Number, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScalarKind {
    String,
    Integer,
    Number,
    Boolean,
}

#[derive(Clone, Debug)]
enum FieldShape {
    Scalar(ScalarKind),
    Array(ScalarKind),
}

#[derive(Clone, Default)]
pub(super) struct InputFields {
    pub(super) expects_object: bool,
    fields: BTreeMap<String, FieldShape>,
}

impl InputFields {
    pub(super) fn from_descriptor(descriptor: &ProcedureDescriptor) -> Self {
        let Ok(set) = schema::normalize(&(descriptor.input)()) else {
            return Self::default();
        };
        let resolved = resolve_object(&set.root, &set.types);
        let expects_object = resolved.as_ref().is_some_and(|object| {
            object.get("type").and_then(Value::as_str) == Some("object")
                || object.get("properties").is_some()
        });
        let Some(properties) = resolved
            .as_ref()
            .and_then(|object| object.get("properties"))
            .and_then(Value::as_object)
        else {
            return Self {
                expects_object,
                fields: BTreeMap::new(),
            };
        };
        let fields = properties
            .iter()
            .filter_map(|(name, property)| {
                classify_property(property, &set.types).map(|shape| (name.clone(), shape))
            })
            .collect();
        Self {
            expects_object,
            fields,
        }
    }

    pub(super) fn parse_scalar(&self, key: &str, raw: &str) -> Value {
        match self.fields.get(key) {
            Some(FieldShape::Scalar(kind) | FieldShape::Array(kind)) => coerce(*kind, raw),
            None => Value::String(raw.to_owned()),
        }
    }

    pub(super) fn is_array(&self, key: &str) -> bool {
        matches!(self.fields.get(key), Some(FieldShape::Array(_)))
    }
}

fn resolve_object(root: &Value, types: &BTreeMap<String, Value>) -> Option<Value> {
    if let Some(merged) = merge_all_of(root, types) {
        return Some(merged);
    }
    let (stripped, _) = split_nullable(root);
    match ref_name(&stripped) {
        Some(name) => types.get(name).cloned(),
        None => Some(stripped),
    }
}

fn classify_property(property: &Value, types: &BTreeMap<String, Value>) -> Option<FieldShape> {
    let (stripped, _) = split_nullable(property);
    let target = match ref_name(&stripped) {
        Some(name) => {
            let resolved = types.get(name)?;
            let (inner, _) = split_nullable(resolved);
            inner
        }
        None => stripped,
    };
    match target.get("type").and_then(Value::as_str) {
        Some("integer") => Some(FieldShape::Scalar(ScalarKind::Integer)),
        Some("number") => Some(FieldShape::Scalar(ScalarKind::Number)),
        Some("boolean") => Some(FieldShape::Scalar(ScalarKind::Boolean)),
        Some("string") => Some(FieldShape::Scalar(ScalarKind::String)),
        Some("array") => {
            let item = target
                .get("items")
                .and_then(|items| match classify_property(items, types) {
                    Some(FieldShape::Scalar(kind)) => Some(kind),
                    _ => None,
                })
                .unwrap_or(ScalarKind::String);
            Some(FieldShape::Array(item))
        }
        _ => None,
    }
}

fn coerce(kind: ScalarKind, raw: &str) -> Value {
    match kind {
        ScalarKind::String => Value::String(raw.to_owned()),
        ScalarKind::Integer => raw
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| raw.parse::<u64>().map(Value::from))
            .unwrap_or_else(|_| Value::String(raw.to_owned())),
        ScalarKind::Number => raw
            .parse::<f64>()
            .ok()
            .and_then(Number::from_f64)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(raw.to_owned())),
        ScalarKind::Boolean => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(raw.to_owned()),
        },
    }
}
