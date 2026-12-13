//! 倒计时：服务端只下发截止时刻与显示格式，逐秒刷新由 runtime 的 `kxedCountdown` 组件完成，组件不注册服务端定时器，也不因每秒变化产生往返。首屏文字按渲染时刻算好，脚本未就绪时也有读数。

use super::utc::{iso_utc, unix_ms};
use crate::sdui::RenderSink;
use std::time::SystemTime;

pub(super) struct Countdown {
    pub deadline: SystemTime,
    pub format: String,
    pub finish_action: Option<String>,
}

impl Countdown {
    pub fn render(&self, class: &str, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        let deadline_ms = unix_ms(self.deadline);
        let remaining = deadline_ms
            .saturating_sub(unix_ms(SystemTime::now()))
            .max(0);
        let class_attr = format!("{class} kxed-stat-countdown");
        let datetime = iso_utc(self.deadline);
        let deadline_str = deadline_ms.to_string();
        let text = format_remaining(remaining, &self.format);
        sink.render(crate::view! {
            <time
                class={&class_attr}
                role="timer"
                datetime={&datetime}
                data-kxed-deadline={&deadline_str}
                data-kxed-format={&self.format}
                x-data="kxedCountdown()"
                x-text="text"
                data-kxed-finish={self.finish_action.as_deref()}
            >{&text}</time>
        });
    }
}

/// 剩余毫秒按格式写成文本，与 runtime `kxedCountdown` 的 `formatRemaining` 是同一套规则：`D` 是天数，出现 `D` 时 `HH` 只取一天之内的小时，否则 `HH` 累计全部小时；`mm`、`ss` 补足两位。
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
