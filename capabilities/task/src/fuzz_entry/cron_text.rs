use crate::{CronOccurrenceId, CronSchedule, CronScheduleId, DeadLetterCursor, TaskId};
use serde::de::value::{Error as ValueError, StrDeserializer};
use serde::Deserialize;
use std::fmt::Display;
use std::str::FromStr;
use std::time::{Duration, SystemTime};

fn display_round_trip<T: FromStr + Display + PartialEq + std::fmt::Debug>(text: &str) -> bool {
    let Ok(value) = text.parse::<T>() else {
        return false;
    };
    let again = value.to_string().parse::<T>().ok();
    assert_eq!(
        again,
        Some(value),
        "an id parses back from its Display form"
    );
    true
}

/// 游标经 `Query` 与 `Json` 进出时走 serde，接受与否和得到的值必须与 `FromStr` 一致。
fn cursor_round_trip(text: &str) -> bool {
    let deserialized = DeadLetterCursor::deserialize(StrDeserializer::<ValueError>::new(text));
    assert_eq!(deserialized.ok(), text.parse::<DeadLetterCursor>().ok());
    display_round_trip::<DeadLetterCursor>(text)
}

/// 客户端提交的 Cron 表达式与 Task、Cron id、死信游标文本。接受的表达式规范化形式再解析得到同一计划，
/// 持久形式与原计划触发时刻一致，取下一次 occurrence 不 panic；接受的 id 与游标按 Display 写回再解析得到同值。
pub fn cron_and_ids(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let ids = display_round_trip::<TaskId>(text)
        | display_round_trip::<CronScheduleId>(text)
        | display_round_trip::<CronOccurrenceId>(text)
        | cursor_round_trip(text);
    let Ok(schedule) = CronSchedule::parse(text) else {
        return ids;
    };
    let normalized = CronSchedule::parse_normalized(schedule.normalized())
        .expect("a normalized schedule parses");
    assert_eq!(normalized.normalized(), schedule.normalized());
    assert!(normalized.same_occurrences(&schedule));
    let persisted = schedule.persisted();
    assert!(persisted.same_occurrences(&schedule));
    let reloaded =
        CronSchedule::parse_stored(persisted.as_str()).expect("a persisted schedule parses");
    assert_eq!(reloaded.normalized(), persisted.normalized());
    let _ = schedule.persisted_expression();
    let _ = schedule.literal_expansion();
    let _ = schedule.shadows_crontab();
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    if let Some(next) = schedule.compiled().next_after(start) {
        assert!(next > start);
    }
    true
}
