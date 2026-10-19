//! 倒计时：服务端只下发截止时刻与显示格式，逐秒刷新由 runtime 的 `kxedCountdown` 组件完成，
//! 组件不注册服务端定时器，也不因每秒变化产生往返。首屏文字按渲染时刻算好，脚本未就绪时也有读数。

use super::utc::{iso_utc, unix_millis};
use crate::{Html, HtmlTime, ToHtml};
use std::time::SystemTime;

pub(super) struct Countdown {
    pub deadline: SystemTime,
    pub format: String,
    pub finish_action: Option<String>,
}

impl Countdown {
    pub fn render(&self, class: &str) -> Html {
        let deadline_ms = unix_millis(self.deadline);
        let remaining = deadline_ms
            .saturating_sub(unix_millis(SystemTime::now()))
            .max(0);
        let mut time = HtmlTime::new()
            .class(class)
            .class("kxed-stat-countdown")
            .role("timer")
            .datetime(iso_utc(self.deadline))
            .data("kxed-deadline", deadline_ms.to_string())
            .data("kxed-format", &self.format)
            .attr("x-data", "kxedCountdown()")
            .attr("x-text", "text")
            .child(Html::text(&format_remaining(remaining, &self.format)));
        if let Some(action) = &self.finish_action {
            time = time.data("kxed-finish", action);
        }
        time.to_html()
    }
}

/// 剩余毫秒按格式写成文本，与 runtime `kxedCountdown` 的 `formatRemaining` 是同一套规则：`D` 是天数，
/// 出现 `D` 时 `HH` 只取一天之内的小时，否则 `HH` 累计全部小时；`mm`、`ss` 补足两位。
pub fn format_remaining(remaining_ms: i64, format: &str) -> String {
    let total = remaining_ms.max(0) / 1000;
    let with_days = format.contains('D');
    let days = total / 86_400;
    let hours = if with_days {
        (total % 86_400) / 3600
    } else {
        total / 3600
    };
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    format
        .replace("HH", &format!("{hours:02}"))
        .replace("mm", &format!("{minutes:02}"))
        .replace("ss", &format!("{seconds:02}"))
        .replace('D', &days.to_string())
}
