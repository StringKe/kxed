//! 倒计时：服务端只下发截止时刻（Unix 毫秒）与显示格式，逐秒刷新由浏览器里的 Alpine 组件完成，
//! 组件不注册服务端定时器，也不因每秒变化产生往返。首屏文字按渲染时刻算好，脚本未就绪时也有读数。

use crate::{Html, HtmlTime, ToHtml};
use std::time::{SystemTime, UNIX_EPOCH};

/// 浏览器端的计时组件，挂在 `x-data` 上。它读 `data-kxed-deadline` 与 `data-kxed-format`，
/// morph 换掉截止时刻之后下一秒即按新值计算。
const COUNTDOWN_SCRIPT: &str = include_str!("../../assets/countdown.js");

pub(super) struct Countdown {
    pub deadline_ms: i64,
    pub format: String,
    pub finish_action: Option<String>,
}

impl Countdown {
    pub fn render(&self, class: &str) -> Html {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
            });
        let remaining = self.deadline_ms.saturating_sub(now).max(0);
        let mut time = HtmlTime::new()
            .class(class)
            .class("kxed-stat-countdown")
            .role("timer")
            .datetime(iso_utc(self.deadline_ms))
            .data("kxed-deadline", self.deadline_ms.to_string())
            .data("kxed-format", &self.format)
            .attr("x-data", COUNTDOWN_SCRIPT)
            .attr("x-text", "text")
            .child(Html::text(&format_remaining(remaining, &self.format)));
        if let Some(action) = &self.finish_action {
            time = time.data("kxed-finish", action);
        }
        time.to_html()
    }
}

/// 剩余毫秒按格式写成文本，与 `countdown.js` 的 `format` 是同一套规则：`D` 是天数，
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

/// Unix 毫秒写成 RFC 3339 的 UTC 时刻，供 `<time datetime>` 使用。
pub fn iso_utc(unix_ms: i64) -> String {
    let seconds = unix_ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        clock / 3600,
        (clock % 3600) / 60,
        clock % 60
    )
}

/// Howard Hinnant 的 days-from-civil 逆算法，按 400 年周期换算，覆盖负年份。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}
