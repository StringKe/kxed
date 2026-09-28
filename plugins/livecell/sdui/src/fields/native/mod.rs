//! 原生输入控件字段：颜色、日期时间与日期区间。日期时间在浏览器原生控件之外提供纯服务端渲染的
//! 日、月、年三级面板，翻页、切换面板与选值都是 `$field.*` wire action，公历算术自带，
//! 因此不引入日期库也不引入 JS 日历库。

mod builders;
mod calendar;
mod civil;
mod color;
mod level;
#[cfg(test)]
mod panel_tests;
mod pickers;
mod range;
#[cfg(test)]
mod range_tests;
mod range_value;
mod temporal;
#[cfg(test)]
mod tests;

pub use color::ColorPicker;
pub use level::CalendarLevel;
pub use pickers::{DatePicker, DateTimePicker, TimePicker};
pub use range::RangePicker;
pub use range_value::DateRange;
