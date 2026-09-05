//! 原生输入控件字段：颜色与日期时间。日期时间在浏览器原生控件之外提供纯服务端渲染的
//! 月历模式，翻月与选日都是 `$field.select` wire action，公历算术自带，
//! 因此不引入日期库也不引入 JS 日历库。

mod builders;
mod calendar;
mod civil;
mod color;
mod pickers;
mod temporal;
#[cfg(test)]
mod tests;

pub use color::ColorPicker;
pub use pickers::{DatePicker, DateTimePicker, TimePicker};
