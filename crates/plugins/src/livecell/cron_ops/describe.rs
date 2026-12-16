//! Cron 表达式的可读说明。
//! shortcut: 只认 5 段里最常见的四种形态，其余返回 `None` 照原样显示；需要更多形态时再引入成熟的 cron 描述库。

use kxed_livecell::fly::i18n::builtin;
use kxed_livecell::fly::sdui::{MessageArg, PageLanguage};

const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn number(field: &str, max: u32) -> Option<u32> {
    if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    field.parse().ok().filter(|n| *n <= max)
}

/// 0 与 7 都是周日，也接受英文缩写。
fn weekday(field: &str) -> Option<usize> {
    let lower = field.to_ascii_lowercase();
    WEEKDAYS
        .iter()
        .position(|name| *name == lower)
        .or_else(|| number(field, 7).map(|n| n as usize % 7))
}

/// 返回说明文本；表达式不属于已识别的形态时返回 `None`。
pub(super) fn describe(page: &impl PageLanguage, expression: &str) -> Option<String> {
    let fields: Vec<&str> = expression.split_whitespace().collect();
    let [minute, hour, day, month, dow] = fields[..] else {
        return None;
    };
    if day != "*" || month != "*" {
        return None;
    }
    let text = |key: &str, args: &[(&str, MessageArg)]| builtin().text_with(page, key, args);
    let minute_n = number(minute, 59);
    match (minute, hour, dow) {
        ("*", "*", "*") => Some(text("fly-cron-every-minute", &[])),
        (_, "*", "*") => Some(text(
            "fly-cron-hourly",
            &[("minute", MessageArg::from(minute_n?.to_string()))],
        )),
        (_, _, _) => {
            let time = format!("{:02}:{:02}", number(hour, 23)?, minute_n?);
            let time = MessageArg::from(time);
            if dow == "*" {
                return Some(text("fly-cron-daily", &[("time", time)]));
            }
            let name = text(&format!("fly-cron-weekday-{}", weekday(dow)?), &[]);
            Some(text(
                "fly-cron-weekly",
                &[("weekday", MessageArg::from(name)), ("time", time)],
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::describe;
    use kxed_livecell::fly::sdui::Language;

    #[test]
    fn common_shapes_read_in_both_languages() {
        let (zh, en) = (
            Language::parse("zh-CN").unwrap(),
            Language::parse("en").unwrap(),
        );
        for (expr, zh_text, en_text) in [
            ("* * * * *", "每分钟", "Every minute"),
            ("5 * * * *", "每小时第 5 分", "Hourly at minute 5"),
            ("0 9 * * *", "每天 09:00", "Daily at 09:00"),
            ("30 18 * * 1", "每周一 18:30", "Every Monday at 18:30"),
            ("0 2 * * SUN", "每周日 02:00", "Every Sunday at 02:00"),
            ("0 2 * * 7", "每周日 02:00", "Every Sunday at 02:00"),
        ] {
            assert_eq!(describe(&zh, expr).as_deref(), Some(zh_text), "{expr}");
            assert_eq!(describe(&en, expr).as_deref(), Some(en_text), "{expr}");
        }
    }

    #[test]
    fn other_shapes_are_left_as_is() {
        let en = Language::parse("en").unwrap();
        for expr in [
            "*/5 * * * *",
            "0 9 1 * *",
            "0 9-17 * * *",
            "0 24 * * *",
            "0 9 * * 1,2",
            "0 0 9 * * *",
            "TZ=UTC 0 9 * * *",
        ] {
            assert_eq!(describe(&en, expr), None, "{expr}");
        }
    }
}
