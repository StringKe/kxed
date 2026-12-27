//! 动态 gRPC 字段编号基线：固定已发布字段号、保留已删字段号为 `reserved`、新字段从 `max + 1` 追加，
//! 并在构建/预检期阻断不兼容变更或编号冲突。

use super::types::short_type;
use prost_types::descriptor_proto::ReservedRange;
use prost_types::field_descriptor_proto::Label;
use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const BASELINE_VERSION: u32 = 1;
const MIN_FIELD_NUMBER: i32 = 1;
const MAX_FIELD_NUMBER: i32 = 536_870_911;
const PROTOBUF_RESERVED_START: i32 = 19_000;
const PROTOBUF_RESERVED_END: i32 = 19_999;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldNumbersBaseline {
    pub version: u32,
    #[serde(default)]
    pub messages: BTreeMap<String, MessageBaseline>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MessageBaseline {
    #[serde(default)]
    pub fields: BTreeMap<String, FieldBaseline>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub reserved: BTreeSet<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldBaseline {
    pub number: i32,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeated: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl FieldNumbersBaseline {
    pub(crate) fn parse(raw: &str) -> Result<Self, String> {
        let baseline: Self = serde_json::from_str(raw)
            .map_err(|error| format!("invalid gRPC field numbers baseline JSON: {error}"))?;
        baseline.validate()?;
        Ok(baseline)
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != BASELINE_VERSION {
            return Err(format!(
                "unsupported gRPC field numbers baseline version `{}`; expected `{BASELINE_VERSION}`",
                self.version
            ));
        }
        for (message_name, message) in &self.messages {
            for &number in &message.reserved {
                ensure_valid_number(message_name, None, number)?;
            }
            let mut used = BTreeMap::new();
            for (field_name, field) in &message.fields {
                ensure_valid_number(message_name, Some(field_name), field.number)?;
                if field.kind.trim().is_empty() {
                    return Err(format!(
                        "gRPC baseline field `{message_name}.{field_name}` has an empty type"
                    ));
                }
                if message.reserved.contains(&field.number) {
                    return Err(format!(
                        "gRPC baseline field `{message_name}.{field_name}` reuses reserved field number {}",
                        field.number
                    ));
                }
                if let Some(prev) = used.insert(field.number, field_name.as_str()) {
                    return Err(format!(
                        "gRPC baseline message `{message_name}` assigns duplicate field number {} to `{prev}` and `{field_name}`",
                        field.number
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn from_file(
        file: &FileDescriptorProto,
        previous: Option<&Self>,
    ) -> Result<Self, String> {
        let mut messages = BTreeMap::new();
        for message in &file.message_type {
            let name = message.name.clone().unwrap_or_default();
            let mut fields = BTreeMap::new();
            for field in &message.field {
                let field_name = field.name.clone().unwrap_or_default();
                let (kind, repeated) = field_signature(field);
                fields.insert(
                    field_name,
                    FieldBaseline {
                        number: field.number(),
                        kind,
                        repeated,
                    },
                );
            }
            let mut reserved = BTreeSet::new();
            for range in &message.reserved_range {
                let start = range.start.unwrap_or(0);
                let end = range.end.unwrap_or(start);
                for number in start..end {
                    reserved.insert(number);
                }
            }
            messages.insert(name, MessageBaseline { fields, reserved });
        }
        if let Some(previous) = previous {
            for (name, old_message) in &previous.messages {
                if messages.contains_key(name) {
                    continue;
                }
                let mut reserved = old_message.reserved.clone();
                reserved.extend(old_message.fields.values().map(|field| field.number));
                messages.insert(
                    name.clone(),
                    MessageBaseline {
                        fields: BTreeMap::new(),
                        reserved,
                    },
                );
            }
        }
        let baseline = Self {
            version: BASELINE_VERSION,
            messages,
        };
        baseline.validate()?;
        Ok(baseline)
    }

    pub(crate) fn to_pretty_json(&self) -> Result<String, String> {
        let mut out = serde_json::to_string_pretty(self)
            .map_err(|error| format!("failed to serialize gRPC field numbers baseline: {error}"))?;
        out.push('\n');
        Ok(out)
    }
}

/// 按基线稳定字段号、将删除字段的旧号写入 `reserved_range` 并拦截不兼容类型变更。
pub(crate) fn apply_baseline(
    file: &mut FileDescriptorProto,
    baseline: Option<&FieldNumbersBaseline>,
) -> Result<(), String> {
    let Some(baseline) = baseline else {
        for message in &mut file.message_type {
            assign_fresh_numbers(message)?;
        }
        return Ok(());
    };
    for message in &mut file.message_type {
        let name = message.name.as_deref().unwrap_or_default().to_owned();
        let Some(old) = baseline.messages.get(&name) else {
            assign_fresh_numbers(message)?;
            continue;
        };
        apply_message_baseline(&name, message, old)?;
    }
    Ok(())
}

fn assign_fresh_numbers(message: &mut DescriptorProto) -> Result<(), String> {
    let mut current = 0;
    for field in &mut message.field {
        current = next_field_number(current)?;
        field.number = Some(current);
    }
    Ok(())
}

fn apply_message_baseline(
    message_name: &str,
    message: &mut DescriptorProto,
    old: &MessageBaseline,
) -> Result<(), String> {
    let mut max_number = old
        .fields
        .values()
        .map(|field| field.number)
        .chain(old.reserved.iter().copied())
        .max()
        .unwrap_or(0);
    let mut current_names = BTreeSet::new();
    for field in &mut message.field {
        let field_name = field.name.as_deref().unwrap_or_default().to_owned();
        current_names.insert(field_name.clone());
        let (kind, repeated) = field_signature(field);
        if let Some(prev) = old.fields.get(&field_name) {
            if prev.kind != kind || prev.repeated != repeated {
                return Err(format!(
                    "incompatible gRPC schema change for `{message_name}.{field_name}`: baseline has `{}`, current has `{}`; bump API generation or use a new procedure name",
                    format_signature(&prev.kind, prev.repeated),
                    format_signature(&kind, repeated),
                ));
            }
            field.number = Some(prev.number);
        } else {
            max_number = next_field_number(max_number)?;
            field.number = Some(max_number);
        }
    }
    let mut reserved = old.reserved.clone();
    for (old_name, old_field) in &old.fields {
        if !current_names.contains(old_name) {
            reserved.insert(old_field.number);
        }
    }
    message.reserved_range = to_reserved_ranges(&reserved);
    message.field.sort_by_key(FieldDescriptorProto::number);
    Ok(())
}

fn field_signature(field: &FieldDescriptorProto) -> (String, bool) {
    (short_type(field), field.label() == Label::Repeated)
}

fn format_signature(kind: &str, repeated: bool) -> String {
    if repeated {
        format!("repeated {kind}")
    } else {
        kind.to_owned()
    }
}

fn to_reserved_ranges(numbers: &BTreeSet<i32>) -> Vec<ReservedRange> {
    let mut ranges: Vec<ReservedRange> = Vec::new();
    for &number in numbers {
        if let Some(last) = ranges.last_mut()
            && last.end == Some(number)
        {
            last.end = Some(number + 1);
            continue;
        }
        ranges.push(ReservedRange {
            start: Some(number),
            end: Some(number + 1),
        });
    }
    ranges
}

fn ensure_valid_number(
    message_name: &str,
    field_name: Option<&str>,
    number: i32,
) -> Result<(), String> {
    if (MIN_FIELD_NUMBER..=MAX_FIELD_NUMBER).contains(&number)
        && !(PROTOBUF_RESERVED_START..=PROTOBUF_RESERVED_END).contains(&number)
    {
        return Ok(());
    }
    match field_name {
        Some(field) => Err(format!(
            "gRPC baseline field `{message_name}.{field}` has invalid protobuf field number {number}"
        )),
        None => Err(format!(
            "gRPC baseline message `{message_name}` has invalid reserved field number {number}"
        )),
    }
}

fn next_field_number(current: i32) -> Result<i32, String> {
    let mut next = current
        .checked_add(1)
        .ok_or_else(|| "too many protobuf fields".to_owned())?;
    if (PROTOBUF_RESERVED_START..=PROTOBUF_RESERVED_END).contains(&next) {
        next = PROTOBUF_RESERVED_END + 1;
    }
    if next > MAX_FIELD_NUMBER {
        return Err("protobuf field number exceeded maximum 536870911".to_owned());
    }
    Ok(next)
}
