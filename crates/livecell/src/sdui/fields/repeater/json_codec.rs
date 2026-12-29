use super::Repeater;
use crate::sdui::schema::{ClosureCtx, Schema};
use serde_json::{Map, Value};

pub(super) fn dehydrate_json_string(plain: &Repeater, ctx: &ClosureCtx<'_>) -> Value {
    let raw = ctx.get(ctx.name());
    let items = match raw {
        None | Some(Value::Null) => return Value::String("[]".to_string()),
        Some(Value::Array(items)) => items.clone(),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Value::String("[]".to_string());
            }
            match serde_json::from_str::<Value>(trimmed) {
                Ok(Value::Array(items)) => items,
                _ => return Value::String(text.clone()),
            }
        }
        Some(other) => return other.clone(),
    };
    if items.is_empty() {
        return Value::String("[]".to_string());
    }
    let has_children = plain.has_template || !plain.columns.is_empty() || !plain.items.is_empty();
    let final_items = if has_children {
        let plain_name = plain.field.name.get(ctx);
        let mut temp_map = Map::new();
        temp_map.insert(plain_name.clone(), Value::Array(items));
        let temp_store = Value::Object(temp_map);
        let anonymous = crate::sdui::Viewer::anonymous();
        let viewer = ctx.viewer().unwrap_or(&anonymous);
        let dehydrated = crate::sdui::Dehydrator::from_schema(
            Schema::new().component(plain.clone()),
        )
        .apply_as(&temp_store, viewer, ctx.operation());
        dehydrated
            .get(&plain_name)
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()))
    } else {
        Value::Array(items)
    };
    Value::String(serde_json::to_string(&final_items).expect("repeater json array serializes"))
}

impl Repeater {
    /// 以 JSON 数组字符串双向读写：水合时自动解析 `Value::String` JSON 数组，提交时序列化回 JSON 数组字符串。
    pub fn json_string(mut self) -> Self {
        self.json_string = true;
        self.with_nested()
    }
}
