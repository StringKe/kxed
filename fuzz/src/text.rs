//! 来自 URL、路径参数与请求头的文本：SDUI 表格 query string、日期区间，Task 与 Cron 的 id、
//! Cron 表达式、审计 actor id，以及 Livecell 的 locale 协商输入。

use kxed_core::audit::{ActorIdKind, ActorIdValue};
use kxed_livecell_sdui::{
    DateRange, SortDirection, TableCapabilities, TableQuery, TableSort, TableUrl,
};
use kxed_task::{CronOccurrenceId, CronSchedule, CronScheduleId, TaskId};
use serde_json::json;

fn table() -> TableUrl {
    TableUrl::new("users").with_capabilities(
        TableCapabilities::new()
            .global_search()
            .sortable(["name", "age"])
            .searchable(["email"])
            .filters(["status", "tags", "joined"])
            .groups(["status"])
            .columns(["name", "age", "email", "status"]),
    )
}

/// 首字节选分页模式（页码或游标），其余是 query string。解出的查询写回 URL 再解一次必须得到同一查询。
pub fn sdui_query_text(data: &[u8]) -> bool {
    let Some((mode, rest)) = data.split_first() else {
        return false;
    };
    let Ok(query) = std::str::from_utf8(rest) else {
        return false;
    };
    let mut defaults = TableQuery::new()
        .with_sort(TableSort::new("name", SortDirection::Ascending))
        .with_filter("status", json!("active"))
        .with_filter("tags", json!(["a"]))
        .with_filter("joined", json!({"start": null, "end": null}));
    if mode % 2 == 1 {
        defaults = defaults.cursor_pagination();
    }
    let url = table();
    let decoded = url.decode(query, &defaults);
    let encoded = url.encode("", &decoded, &defaults);
    assert_eq!(
        url.decode(&encoded, &defaults),
        decoded,
        "query string {encoded}"
    );
    let _ = DateRange::parse(query);
    decoded != defaults
}

/// 文本 id 与表达式：接受的输入显示后必须解回同一个值；Task 与 Cron 计划 id 的显示形式是小写十六进制。
pub fn config_values(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let mut accepted = false;
    if let Ok(id) = text.parse::<TaskId>() {
        assert_eq!(id.to_string(), text.to_ascii_lowercase());
        accepted = true;
    }
    if let Ok(id) = text.parse::<CronScheduleId>() {
        assert_eq!(id.to_string(), text.to_ascii_lowercase());
        accepted = true;
    }
    if let Ok(id) = text.parse::<CronOccurrenceId>() {
        assert_eq!(id.to_string().parse::<CronOccurrenceId>().ok(), Some(id));
        accepted = true;
    }
    if let Ok(schedule) = CronSchedule::parse(text) {
        assert_eq!(
            CronSchedule::parse(schedule.as_str()).ok(),
            Some(schedule.clone())
        );
        CronSchedule::parse(schedule.normalized()).expect("the normalized expression parses");
        accepted = true;
    }
    for kind in [
        ActorIdKind::BigInt,
        ActorIdKind::Uuid,
        ActorIdKind::Varchar(64),
    ] {
        if let Ok(value) = kind.parse(text) {
            assert_eq!(value.subject().as_deref(), Some(text));
            assert!(!matches!(value, ActorIdValue::Text(ref id) if id.len() > 64));
            accepted = true;
        }
    }
    accepted
}

/// `kxed_locale` cookie、Viewer 偏好与 `Accept-Language` 以 0 字节分隔。协商结果必须在可协商集合里；
/// 能解析的标签按规范写法再解析得到同一个值。
pub fn livecell_locale(data: &[u8]) -> bool {
    use kxed_livecell::{Locale, LocaleInputs};
    let mut parts = data
        .split(|byte| *byte == 0)
        .map(|part| std::str::from_utf8(part).ok());
    let (cookie, viewer, accept_language) = (
        parts.next().flatten(),
        parts.next().flatten(),
        parts.next().flatten(),
    );
    let supported = ["en", "zh-CN", "fr-CA"].map(|tag| Locale::parse(tag).expect("fixed tag"));
    let default = supported[0].clone();
    let inputs = LocaleInputs {
        cookie,
        viewer,
        accept_language,
    };
    let chosen = kxed_livecell::i18n::negotiate(inputs, &supported, &default);
    assert!(supported.contains(&chosen), "{chosen}");
    let mut parsed = false;
    for tag in [cookie, viewer].into_iter().flatten() {
        if let Ok(locale) = Locale::parse(tag) {
            assert_eq!(Locale::parse(locale.as_str()).ok(), Some(locale));
            parsed = true;
        }
    }
    parsed || chosen != default
}

pub(crate) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let query = "users_search=ada&users_sort=age&users_dir=desc&users_f_status=archived&users_f_tags=%5B%22b%22%5D&users_page=3&users_per_page=50&users_cols=name%2Cemail";
    let mut page = vec![0u8];
    page.extend_from_slice(query.as_bytes());
    let mut cursor = vec![1u8];
    cursor.extend_from_slice(b"users_cursor=abc&users_s_email=x%40y");
    let mut seeds = vec![("sdui_query_text", page), ("sdui_query_text", cursor)];
    for text in [
        "0123456789abcdef0123456789abcdef",
        "0123456789abcdef0123456789abcdef:1700000000000:2",
        "*/5 * * * *",
        "0 0 9 * * MON-FRI *",
        "CRON_TZ=America/New_York 0 30 2 * * SUN",
        "42",
        "67e55044-10b1-426f-9247-bb680e5fe0c8",
    ] {
        seeds.push(("config_values", text.as_bytes().to_vec()));
    }
    for text in ["zh-cn\0\0", "\0fr-CA\0", "\0\0de;q=0.9, zh-CN;q=0.8, en;q=0.1"] {
        seeds.push(("livecell_locale", text.as_bytes().to_vec()));
    }
    seeds
}
