//! Schema 记录投影与编辑页缺失字段合并：Repeater 与 Builder 按条目声明逐层过滤，仅保留必要条目身份，敏感旧值与未声明子键不进入页面状态。

#[cfg(feature = "fly")]
use super::dehydrate::remove_path;
use super::dehydrate::{get_path, set_path};
use super::derived::{FieldSet, covers};
use super::nested::NestedField;
use super::{ClosureCtx, IntoSchema, Schema, SchemaSource};
use crate::sdui::{RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

impl Schema {
    /// 从一条记录里只取当前 schema 声明的非敏感字段，记录里的其他键不进结果；Repeater 与 Builder 按条目声明逐层过滤，仅保留必要条目身份。
    pub fn project(&self, record: &Value) -> Value {
        let mut output = Value::Object(Map::new());
        let entries = collect_projection_entries(self.clone().into_schema(), record);
        let mut skipped: Vec<String> = Vec::new();
        for entry in entries {
            if skipped.iter().any(|prefix| covers(prefix, &entry.name)) {
                continue;
            }
            if entry.field.sensitive {
                skipped.push(entry.name);
                continue;
            }
            if let Some(kind) = entry.field.container_kind {
                match get_path(record, &entry.name) {
                    Some(Value::Array(items)) => {
                        set_path(
                            &mut output,
                            &entry.name,
                            Value::Array(kind.skeleton_items(items)),
                        );
                    }
                    Some(Value::Null) => {
                        set_path(&mut output, &entry.name, Value::Null);
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(value) = get_path(record, &entry.name) {
                set_path(&mut output, &entry.name, value.clone());
            }
        }
        output
    }

    /// 把当前 schema 声明的非敏感缺失字段从 `raw` 补进 `target`，保留 `target` 已有值（含显式覆写、空串、null 与脱敏）；
    /// Repeater 与 Builder 按条目声明逐层补齐并仅保留必要身份，且移除当前 schema 标为敏感的路径。
    #[cfg(feature = "fly")]
    pub(crate) fn merge_missing_projection(&self, target: &mut Value, raw: &Value) {
        let entries = collect_projection_entries(self.clone().into_schema(), raw);
        let secret_sentinel = crate::sdui::fields::SecretInput::existing_sentinel();
        let mut skipped: Vec<String> = Vec::new();
        for entry in entries {
            if skipped.iter().any(|prefix| covers(prefix, &entry.name)) {
                continue;
            }
            if entry.field.sensitive {
                if get_path(target, &entry.name) != Some(&secret_sentinel) {
                    remove_path(target, &entry.name);
                }
                skipped.push(entry.name);
                continue;
            }
            if let Some(kind) = entry.field.container_kind {
                match get_path(target, &entry.name) {
                    None => match get_path(raw, &entry.name) {
                        Some(Value::Array(items)) => {
                            set_path(
                                target,
                                &entry.name,
                                Value::Array(kind.skeleton_items(items)),
                            );
                        }
                        Some(Value::Null) => {
                            set_path(target, &entry.name, Value::Null);
                            skipped.push(entry.name);
                        }
                        _ => {
                            skipped.push(entry.name);
                        }
                    },
                    Some(Value::Array(_)) => {}
                    Some(_) => {
                        skipped.push(entry.name);
                    }
                }
                continue;
            }
            if get_path(target, &entry.name).is_none()
                && let Some(value) = get_path(raw, &entry.name)
            {
                set_path(target, &entry.name, value.clone());
            }
        }
    }
}

fn collect_projection_entries(source: SchemaSource, record: &Value) -> Vec<NestedField> {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, record, &viewer, RenderOperation::Direct, false);
    let mut fields = FieldSet::default();
    fields.source(source);
    #[cfg(feature = "fly")]
    fields.include_hidden_containers();
    fields.entries(&ctx)
}
