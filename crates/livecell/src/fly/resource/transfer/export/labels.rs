//! 导出的表头时区标注与单元格时间格式化。

use crate::fly::panel::ViewerTimezone;
use crate::fly::resource::transfer::sheet;
use crate::sdui::cell_text;
use crate::sdui::temporal::{TemporalColumnKind, normalize_temporal_value, split_date};
use serde_json::Value;

/// 为时区感知的 `Instant` 导出列在表头标注时区（如 `创建时间 (Asia/Dubai)`）；`CalendarDate` 与普通列原样保留。
pub(super) fn annotate_export_header(
    label: &str,
    kind: Option<TemporalColumnKind>,
    tz: &ViewerTimezone,
) -> String {
    match kind {
        Some(TemporalColumnKind::Instant { .. }) => {
            let suffix = format!("({})", tz.as_str());
            if label.ends_with(&suffix) {
                label.to_owned()
            } else {
                format!("{label} {suffix}")
            }
        }
        Some(TemporalColumnKind::CalendarDate) | None => label.to_owned(),
    }
}

/// 服务端导出单元格格式化：`Instant` 按目标时区转墙钟，`CalendarDate` 保留纯 `YYYY-MM-DD` 不换算。
pub(super) fn format_export_cell(
    value: Option<&Value>,
    kind: Option<TemporalColumnKind>,
    tz: &ViewerTimezone,
) -> String {
    match kind {
        Some(TemporalColumnKind::Instant { date_only, unit }) => {
            let raw_state = cell_text(value);
            if raw_state.is_empty() {
                return String::new();
            }
            let normalized = normalize_temporal_value(value, &raw_state, unit);
            match tz.format_iso(&normalized) {
                Ok(formatted) => {
                    let out = if date_only {
                        split_date(&formatted)
                    } else {
                        formatted.as_str()
                    };
                    kxed_utils::text::sanitize_spreadsheet_cell(out)
                }
                Err(_) => sheet::cell(value),
            }
        }
        Some(TemporalColumnKind::CalendarDate) => {
            let raw_state = cell_text(value);
            if raw_state.is_empty() {
                return String::new();
            }
            kxed_utils::text::sanitize_spreadsheet_cell(split_date(&raw_state))
        }
        None => sheet::cell(value),
    }
}

#[cfg(test)]
mod tests {
    use super::{annotate_export_header, format_export_cell};
    use crate::fly::panel::ViewerTimezone;
    use crate::sdui::temporal::{TemporalColumnKind, TimestampUnit};
    use serde_json::json;

    #[test]
    fn export_annotates_instant_headers_and_preserves_calendar_dates() {
        let dubai = ViewerTimezone::new("Asia/Dubai").unwrap();
        let instant = Some(TemporalColumnKind::Instant {
            date_only: false,
            unit: TimestampUnit::Auto,
        });
        let cal = Some(TemporalColumnKind::CalendarDate);

        assert_eq!(
            annotate_export_header("创建时间", instant, &dubai),
            "创建时间 (Asia/Dubai)"
        );
        assert_eq!(
            annotate_export_header("创建时间 (Asia/Dubai)", instant, &dubai),
            "创建时间 (Asia/Dubai)"
        );
        assert_eq!(annotate_export_header("账单日", cal, &dubai), "账单日");

        // Instant（ISO 与 Unix 秒）按迪拜 UTC+4 格式化
        assert_eq!(
            format_export_cell(Some(&json!("2026-09-05T11:22:33Z")), instant, &dubai),
            "2026-09-05 15:22:33"
        );
        assert_eq!(
            format_export_cell(Some(&json!(1_788_607_353_i64)), instant, &dubai),
            "2026-09-05 15:22:33"
        );
        // CalendarDate 保持纯 YYYY-MM-DD，即使在负偏移美洲时区也不倒退一天
        let sp = ViewerTimezone::new("America/Sao_Paulo").unwrap();
        assert_eq!(
            format_export_cell(Some(&json!("2026-09-05")), cal, &sp),
            "2026-09-05"
        );
    }
}
