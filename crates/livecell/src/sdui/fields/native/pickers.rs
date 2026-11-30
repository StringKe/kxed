//! 三个时间字段类型。差异只有 `TemporalKind`，声明面与渲染都落在共享实现上。

use super::builders::{temporal_builders, temporal_seconds_builders};
use super::level::CalendarLevel;
use super::temporal::{self, Temporal, TemporalKind};
use crate::sdui::schema::{
    field::Field, field_api::field_builders, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::Html;

/// 日期选择器。默认渲染自定义月历面板，支持日、月、年三种取值粒度。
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
    pub fn level(mut self, level: CalendarLevel) -> Self {
        self.temporal.level = level;
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::Date, ctx)
    }
}

temporal_builders!(DatePicker);
field_builders!(DatePicker);

/// 日期时间选择器。自定义月历面板底部附带时/分/秒选择区，选日只改日期部分，已有时刻原样保留。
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::DateTime, ctx)
    }
}

temporal_builders!(DateTimePicker);
temporal_seconds_builders!(DateTimePicker);
field_builders!(DateTimePicker);

/// 时间选择器。渲染自定义多列时/分/秒浮层与可选快捷芯片，不依赖浏览器原生时间弹窗。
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        temporal::render(&self.field, &self.temporal, TemporalKind::Time, ctx)
    }
}

temporal_builders!(TimePicker);
temporal_seconds_builders!(TimePicker);
field_builders!(TimePicker);
