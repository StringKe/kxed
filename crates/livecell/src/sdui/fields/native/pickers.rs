//! 三个时间字段类型。差异只有 `TemporalKind`，声明面与渲染都落在共享实现上。

use super::builders::{temporal_builders, temporal_seconds_builders};
use super::level::CalendarLevel;
use super::temporal::{self, Temporal, TemporalKind};
use super::tz::{TemporalTimezone, TemporalTimezoneKind, TemporalTimezoneSource};
use crate::sdui::schema::{
    field::{DerivedEntryKind, Field},
    field_api::field_builders,
    ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::RenderSink;

/// 日期选择器。默认渲染自定义月历面板，支持日、月、年三种取值粒度。
pub struct DatePicker {
    pub(crate) field: Field,
    temporal: Temporal,
}

impl DatePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        field.derived_entry = DerivedEntryKind::Date;
        Self {
            field,
            temporal: Temporal::new(),
        }
    }

    /// 取值粒度：`Month` 取 `YYYY-MM`、`Year` 取 `YYYY`，即 MonthPicker 与 YearPicker。非 `Day` 级别跳过时区换算。
    pub fn level(mut self, level: CalendarLevel) -> Self {
        self.temporal.level = level;
        self.sync_dehydrate_timezone();
        self
    }

    /// 启用 `ViewerTimezone` 双向时区换算：渲染时将 UTC 回显为展示时区日期，提交时将展示时区日期转为当日起始 UTC。
    pub fn viewer_time_zone(mut self) -> Self {
        self.temporal.timezone = Some(TemporalTimezoneSource::Viewer);
        self.sync_dehydrate_timezone();
        self
    }

    /// 指定显式 IANA 时区执行双向换算（覆盖 `ViewerTimezone::current()`）。
    pub fn time_zone(mut self, iana: impl IntoClosure<String>) -> Self {
        self.temporal.timezone = Some(TemporalTimezoneSource::Explicit(iana.into_closure()));
        self.sync_dehydrate_timezone();
        self
    }

    fn sync_dehydrate_timezone(&mut self) {
        self.field.dehydrate.temporal_timezone = if self.temporal.level == CalendarLevel::Day {
            self.temporal
                .timezone
                .clone()
                .map(|source| TemporalTimezone {
                    source,
                    kind: TemporalTimezoneKind::Date,
                })
        } else {
            None
        };
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        temporal::render(&self.field, &self.temporal, TemporalKind::Date, ctx, sink);
    }
}

temporal_builders!(DatePicker);
field_builders!(DatePicker);

/// 日期时间选择器。自定义月历面板底部附带时/分/秒选择区，选日只改日期部分，已有时刻原样保留。
pub struct DateTimePicker {
    pub(crate) field: Field,
    temporal: Temporal,
}

impl DateTimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::TEXT_INPUT);
        field.derived_entry = DerivedEntryKind::DateTime;
        Self {
            field,
            temporal: Temporal::new(),
        }
    }

    /// 启用 `ViewerTimezone` 双向时区换算：渲染时将 UTC 回显为展示时区墙钟，提交时将展示时区墙钟转为标准 UTC。
    pub fn viewer_time_zone(mut self) -> Self {
        self.temporal.timezone = Some(TemporalTimezoneSource::Viewer);
        self.field.dehydrate.temporal_timezone = Some(TemporalTimezone {
            source: TemporalTimezoneSource::Viewer,
            kind: TemporalTimezoneKind::DateTime,
        });
        self
    }

    /// 指定显式 IANA 时区执行双向换算（覆盖 `ViewerTimezone::current()`）。
    pub fn time_zone(mut self, iana: impl IntoClosure<String>) -> Self {
        let source = TemporalTimezoneSource::Explicit(iana.into_closure());
        self.temporal.timezone = Some(source.clone());
        self.field.dehydrate.temporal_timezone = Some(TemporalTimezone {
            source,
            kind: TemporalTimezoneKind::DateTime,
        });
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        temporal::render(
            &self.field,
            &self.temporal,
            TemporalKind::DateTime,
            ctx,
            sink,
        );
    }
}

temporal_builders!(DateTimePicker);
temporal_seconds_builders!(DateTimePicker);
field_builders!(DateTimePicker);

/// 时间选择器。渲染自定义多列时/分/秒浮层与可选快捷芯片，不依赖浏览器原生时间弹窗。
pub struct TimePicker {
    pub(crate) field: Field,
    temporal: Temporal,
}

impl TimePicker {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TEXT_INPUT),
            temporal: Temporal::new(),
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        temporal::render(&self.field, &self.temporal, TemporalKind::Time, ctx, sink);
    }
}

temporal_builders!(TimePicker);
temporal_seconds_builders!(TimePicker);
field_builders!(TimePicker);
