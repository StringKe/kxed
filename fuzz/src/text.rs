//! 来自 URL、路径参数与请求头的文本：SDUI 表格 query string、日期区间，Task 与 Cron 的 id、死信游标、Cron 表达式、审计 actor id，HTTP 与 Livecell 的 locale 协商输入、上传 token，以及 Fly 记录路由的主键段。

use kxed_core::audit::{ActorIdKind, ActorIdValue};
use kxed_livecell::fly::seaorm::RecordKey;
use kxed_livecell::sdui::{
    DateRange, SortDirection, TableCapabilities, TableQuery, TableSort, TableUrl,
};
use kxed_runtime::task::{
    CronOccurrenceId, CronSchedule, CronScheduleId, DeadLetterCursor, TaskId,
};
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
    if let Ok(cursor) = text.parse::<DeadLetterCursor>() {
        assert_eq!(
            cursor.to_string().parse::<DeadLetterCursor>().ok(),
            Some(cursor)
        );
        accepted = true;
    }
    if let Ok(schedule) = CronSchedule::parse(text) {
        assert_eq!(
            CronSchedule::parse(schedule.as_str()).ok(),
            Some(schedule.clone())
        );
        CronSchedule::parse_normalized(schedule.normalized())
            .expect("the normalized expression parses");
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

/// `kxed_locale` cookie、账户偏好与 `Accept-Language` 以 0 字节分隔，handler 参数 `RequestLanguage` 与 Livecell 页面共用这一份协商。
/// 协商结果必须在可协商集合里；能解析的标签按规范写法再解析得到同一个值；cookie 头里取到的值与原值一致。
pub fn i18n_locale(data: &[u8]) -> bool {
    use kxed_i18n::{cookie_locale, Locale, LocaleInputs};
    let mut parts = data
        .split(|byte| *byte == 0)
        .map(|part| std::str::from_utf8(part).ok());
    let (path, cookie, viewer, accept_language) = (
        parts.next().flatten(),
        parts.next().flatten(),
        parts.next().flatten(),
        parts.next().flatten(),
    );
    let supported = ["en", "zh-CN", "fr-CA"].map(|tag| Locale::parse(tag).expect("fixed tag"));
    let default = supported[0].clone();
    let inputs = LocaleInputs {
        path,
        cookie,
        viewer,
        accept_language,
    };
    let chosen = kxed_i18n::negotiate(inputs, &supported, &default);
    assert!(supported.contains(&chosen), "{chosen}");
    let mut parsed = false;
    for tag in [cookie, viewer].into_iter().flatten() {
        if let Ok(locale) = Locale::parse(tag) {
            let header = format!("theme=dark; kxed_locale={locale}; kxed_locale=en");
            assert_eq!(cookie_locale(&header), Some(locale.as_str()));
            assert_eq!(Locale::parse(locale.as_str()).ok(), Some(locale));
            parsed = true;
        }
    }
    parsed || chosen != default
}

/// 上传 token 来自浏览器写回的字段值与业务记录，以 0 字节分出租户。只有签发结果能验过，验过时返回的对象引用必须是 token 去掉最后一段，换一个租户必须验不过。
pub fn livecell_upload_token(data: &[u8]) -> bool {
    use kxed_livecell::{UploadTokenKey, Viewer};
    let mut parts = data.splitn(2, |byte| *byte == 0);
    let (Some(Ok(token)), tenant) = (
        parts.next().map(std::str::from_utf8),
        parts.next().and_then(|part| std::str::from_utf8(part).ok()),
    ) else {
        return false;
    };
    let viewer = match tenant {
        Some(tenant) => Viewer::authenticated("fuzz").with_tenant(tenant),
        None => Viewer::anonymous(),
    };
    let key = UploadTokenKey::from_secret(&[7; 32]).expect("fixed secret");
    if let Some(reference) = key.open(token, &viewer) {
        assert_eq!(key.sign(reference, &viewer), token);
        return true;
    }
    if token.is_empty() {
        return false;
    }
    let signed = key.sign(token, &viewer);
    assert_eq!(key.open(&signed, &viewer), Some(token));
    let other = Viewer::authenticated("fuzz").with_tenant(format!("{}x", tenant.unwrap_or("")));
    assert_eq!(key.open(&signed, &other), None);
    true
}

/// 首字节对 3 取余选主键类型（整数、文本、复合），其余是 Fly 记录路由的路径段。
/// 接受的段按规范写法显示后与原文相同，再解析得到同一个键。
pub fn fly_record_key(data: &[u8]) -> bool {
    let Some((kind, rest)) = data.split_first() else {
        return false;
    };
    let Ok(raw) = std::str::from_utf8(rest) else {
        return false;
    };
    match kind % 3 {
        0 => record_key::<i64>(raw),
        1 => record_key::<String>(raw),
        _ => record_key::<(i64, String)>(raw),
    }
}

fn record_key<T>(raw: &str) -> bool
where
    T: serde::de::DeserializeOwned + serde::Serialize + PartialEq + std::fmt::Debug,
{
    let Ok(key) = raw.parse::<RecordKey<T>>() else {
        return false;
    };
    let shown = key.to_string();
    assert_eq!(shown, raw);
    assert_eq!(shown.parse::<RecordKey<T>>().ok().as_ref(), Some(&key));
    true
}

/// 列表接口的查询串与 `after` 游标：接受的游标重新签发后解回同一列值，页码分页生成的链接再解析得到同一 `per_page`。
pub fn http_page_query(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let mut accepted = false;
    if let Ok(cursor) = kxed_core::Cursor::parse(text) {
        if cursor.token().len() <= kxed_core::MAX_CURSOR_BYTES {
            let again = kxed_core::Cursor::parse(cursor.token()).expect("an issued cursor parses");
            assert_eq!(again, cursor);
        }
        accepted = true;
    }
    let Ok(uri) = format!("/items?{text}").parse::<kxed::axum::http::Uri>() else {
        return accepted;
    };
    if let Ok(page) = kxed_core::PageQuery::from_uri(&uri) {
        let total = page.offset().saturating_add(1);
        let links = kxed_core::Collection::<u8>::paged(Vec::new(), total, &page).links;
        for link in [links.first, links.last, links.prev, links.next]
            .into_iter()
            .flatten()
        {
            let link_uri = link.parse().expect("a page link is a URI");
            let again = kxed_core::PageQuery::from_uri(&link_uri).expect("a page link parses");
            assert_eq!(again.per_page(), page.per_page(), "{link}");
        }
        accepted = true;
    }
    if let Ok(query) = kxed_core::CursorQuery::from_uri(&uri) {
        let next = kxed_core::Cursor::new(vec![json!(1)]);
        let links =
            kxed_core::Collection::<u8>::cursored(Vec::new(), Some(next.clone()), &query).links;
        let link_uri = links.next.expect("next link").parse().expect("URI");
        let again = kxed_core::CursorQuery::from_uri(&link_uri).expect("the next link parses");
        assert_eq!((again.after(), again.limit()), (Some(&next), query.limit()));
        accepted = true;
    }
    accepted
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
        "1700000000001.1699999999000.5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
        "*/5 * * * *",
        "0 0 9 * * MON-FRI *",
        "0 9 * * 1-5",
        "0 10 * * 1-7",
        "0 0 9 * * 1-5 *",
        "CRON_TZ=America/New_York 0 30 2 * * SUN",
        "42",
        "67e55044-10b1-426f-9247-bb680e5fe0c8",
    ] {
        seeds.push(("config_values", text.as_bytes().to_vec()));
    }
    for text in [
        "zh-cn\0\0",
        "\0fr-CA\0",
        "\0\0de;q=0.9, zh-CN;q=0.8, en;q=0.1",
    ] {
        seeds.push(("i18n_locale", text.as_bytes().to_vec()));
    }
    let key = kxed_livecell::UploadTokenKey::from_secret(&[7; 32]).expect("fixed secret");
    let tenant = kxed_livecell::Viewer::authenticated("fuzz").with_tenant("7");
    let mut issued = key
        .sign("uploads/0123456789abcdef/report.pdf", &tenant)
        .into_bytes();
    issued.extend_from_slice(b"\x007");
    seeds.push(("livecell_upload_token", issued));
    let anonymous = kxed_livecell::Viewer::anonymous();
    let unscoped = key.sign("uploads/p/a.png", &anonymous).into_bytes();
    seeds.push(("livecell_upload_token", unscoped));
    seeds.push((
        "livecell_upload_token",
        b"uploads/p/forged.png\x007".to_vec(),
    ));
    for (kind, text) in [(0u8, "42"), (1, "order 7/a"), (2, "[7,\"a b\"]")] {
        let mut seed = vec![kind];
        seed.extend_from_slice(text.as_bytes());
        seeds.push(("fly_record_key", seed));
    }
    seeds.push(("http_page_query", b"page=2&per_page=20&q=a%20b".to_vec()));
    seeds.push(("http_page_query", b"WzQyXQ".to_vec()));
    seeds
}
