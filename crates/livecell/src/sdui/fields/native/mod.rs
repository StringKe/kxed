//! 日期、时间、日期区间与取色器字段：全部使用自定义浮层面板，不依赖浏览器原生日期/时间/取色弹窗。
//! 日期与日期时间提供纯服务端渲染的日、月、年三级面板，公历算术自带，不引入日期库或外部 JS 日历库。

mod builders;
mod calendar;
mod civil;
mod color;
mod level;
mod picker_input;
mod pickers;
mod range;
mod range_calendar;
mod range_presets;
#[cfg(test)]
mod range_tests;
mod range_value;
mod temporal;
#[cfg(test)]
mod tests;
mod time_panel;
pub(crate) mod tz;

pub use color::ColorPicker;
pub use level::CalendarLevel;
pub(crate) use picker_input::{render_trigger, trigger_base};
pub use pickers::{DatePicker, DateTimePicker, TimePicker};
pub use range::RangePicker;
pub(crate) use range_calendar::{
    Part as RangePart, calendar_popover_motion, initial_month, month_key, month_names,
    render_calendar_core, render_range_text,
};
pub use range_presets::RangePreset;
pub use range_value::DateRange;
