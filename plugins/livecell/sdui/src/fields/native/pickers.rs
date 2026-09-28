//! 三个时间字段类型。差异只有 `TemporalKind`，声明面与渲染都落在共享实现上。

use super::builders::{temporal_builders, temporal_seconds_builders};
use super::level::CalendarLevel;
use super::temporal::{self, Temporal, TemporalKind};
use crate::schema::{
    field::Field, field_api::field_builders, ClosureCtx, ElementKind, IntoClosure,
};
use crate::Html;

/// 日期选择器。默认渲染 `<input type="date">`，`calendar()` 或非日粒度的 `level` 改用服务端月历。
pub struct DatePicker {
    pub(super) field: Field,
    temporal: Temporal,
}

impl DatePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            temporal: Temporal::new(),
        }
    }

    /// 取值粒度：`Month` 取 `YYYY-MM`、`Year` 取 `YYYY`，即 MonthPicker 与 YearPicker。
    /// 非日粒度总是渲染服务端面板，`native_if` 对它不起作用。
    pub fn level(mut self, level: CalendarLevel) -> Self {
        self.temporal.level = level;
        self
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::Date, context)
    }
}

temporal_builders!(DatePicker);
field_builders!(DatePicker);

/// 日期时间选择器。月历模式下选日只改日期部分，已有的时刻原样保留。
pub struct DateTimePicker {
    pub(super) field: Field,
    temporal: Temporal,
}

impl DateTimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            temporal: Temporal::new(),
        }
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::DateTime, context)
    }
}

temporal_builders!(DateTimePicker);
temporal_seconds_builders!(DateTimePicker);
field_builders!(DateTimePicker);

/// 时间选择器。一天之内的取值没有月历可排，因此它始终是原生控件加可选 datalist。
pub struct TimePicker {
    pub(super) field: Field,
    temporal: Temporal,
}

impl TimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            temporal: Temporal::new(),
        }
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::Time, context)
    }
}

temporal_builders!(TimePicker);
temporal_seconds_builders!(TimePicker);
field_builders!(TimePicker);
