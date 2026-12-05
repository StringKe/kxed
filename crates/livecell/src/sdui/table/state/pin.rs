//! 运行时列固定（Pin/Unpin）：支持 `$table.<表>.pin_column` 动作与 `field:$table.<表>.pin` 更新，并同步进 URL 查询参数。

use super::{TableState, TABLE_FIELD_ROOT};
use crate::sdui::table::column::ColumnFixed;
use crate::sdui::table::url::KEY_PIN;
use serde_json::Value;

/// 列设置面板发出的固定列意图键：`{"$pin": "<列名>", "side": "start" | "end" | "none"}`。
pub const COLUMN_PIN: &str = "$pin";

/// 固定列 wire 动作段，完整目标形如 `$table.users.pin_column`。
pub const PIN_COLUMN_SEGMENT: &str = "pin_column";

impl TableState {
    /// 列固定字段的 wire target（`field:$table.<表>.pin`）。
    pub fn pin_target(&self) -> String {
        self.field_target(KEY_PIN)
    }

    /// 列固定动作名（`$table.<表>.pin_column`）。
    pub fn pin_column_action(&self) -> String {
        format!(
            "{}.{}.{}",
            TABLE_FIELD_ROOT,
            self.field_segment(),
            PIN_COLUMN_SEGMENT
        )
    }

    /// 切换某一列的运行时固定状态；若表声明了列白名单，未声明的列会被忽略。
    pub fn pin_column(&mut self, column: impl Into<String>, side: Option<ColumnFixed>) {
        let column = column.into();
        if self.allows_column(&column) {
            self.query.set_pinned_column(column, side);
        }
    }

    pub(super) fn apply_pin(&mut self, value: &Value) {
        match value {
            Value::Object(map) => {
                if let Some(column) = map.get(COLUMN_PIN).and_then(Value::as_str) {
                    if let Some(side) = parse_pin_side(map.get("side")) {
                        self.pin_column(column, side);
                    }
                    return;
                }
                for (column, raw) in map {
                    if let Some(side) = parse_pin_side(Some(raw)) {
                        self.pin_column(column, side);
                    }
                }
            }
            Value::Null => self.query.clear_pinned_columns(),
            _ => {}
        }
    }

    pub(super) fn apply_pin_call(&mut self, target: &str, params: &[Value]) -> bool {
        if target != self.pin_column_action() {
            return false;
        }
        let Some(column) = params.first().and_then(Value::as_str) else {
            return true;
        };
        if let Some(side) = parse_pin_side(params.get(1)) {
            self.pin_column(column, side);
        }
        true
    }

    fn allows_column(&self, column: &str) -> bool {
        if column.is_empty() {
            return false;
        }
        let declared = self.capabilities().declared_columns();
        declared.is_empty() || declared.iter().any(|name| name == column)
    }
}

fn parse_pin_side(value: Option<&Value>) -> Option<Option<ColumnFixed>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(raw)) => match raw.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "unpin" => Some(None),
            other => ColumnFixed::parse(other).map(Some),
        },
        _ => None,
    }
}
