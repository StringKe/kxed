//! `DateEntry` 详情页日期条目合同测试：与 `DateColumn` 行为与 API 对齐。

use super::render;
use crate::sdui::{ClosureCtx, DateEntry};
use serde_json::json;

#[test]
fn date_entry_supports_iso_unix_timestamps_relative_and_utc_title() {
    let html = render(
        json!({
            "iso": "2026-09-05T11:22:33Z",
            "secs": 1_788_607_353_i64,
            "millis": 1_788_607_353_250_i64,
            "empty": null,
        }),
        |infolist| {
            infolist
                .entry(
                    DateEntry::make("iso")
                        .viewer_time_zone()
                        .prefix("at ")
                        .suffix("."),
                )
                .entry(DateEntry::make("secs").relative())
                .entry(DateEntry::make("millis").date_only().utc_tooltip())
                .entry(DateEntry::make("empty").placeholder("--"))
        },
    );

    assert!(
        html.contains("data-livecell-local-time=\"datetime\""),
        "{html}"
    );
    assert!(
        html.contains("title=\"2026-09-05 11:22:33 UTC+00:00\""),
        "{html}"
    );
    assert!(html.contains(">2026-09-05 11:22:33</time>"), "{html}");
    assert!(html.contains("at <time"), "{html}");
    assert!(html.contains("</time>."), "{html}");
    assert!(
        html.contains("data-livecell-local-time=\"relative\""),
        "{html}"
    );
    assert!(
        html.contains("datetime=\"2026-09-05T11:22:33.250Z\""),
        "{html}"
    );
    assert!(html.contains(">2026-09-05</time>"), "{html}");
    assert!(html.contains(">--</span>"), "{html}");
}

#[test]
fn date_entry_custom_formatter_skips_browser_rewrite() {
    let html = render(json!({"iso": "2026-09-05T11:22:33Z"}), |infolist| {
        infolist.entry(
            DateEntry::make("iso")
                .viewer_time_zone()
                .format_state_using(|_: &ClosureCtx| "刚刚"),
        )
    });
    assert!(html.contains(">刚刚</time>"), "{html}");
    assert!(!html.contains("data-livecell-local-time"), "{html}");
}

#[test]
fn date_entry_calendar_date_never_emits_browser_timezone_rewrite() {
    let html = render(json!({"bill_date": "2026-09-05"}), |infolist| {
        infolist.entry(
            DateEntry::make("bill_date")
                .calendar_date()
                .viewer_time_zone(),
        )
    });
    assert!(html.contains("datetime=\"2026-09-05\""), "{html}");
    assert!(html.contains(">2026-09-05</time>"), "{html}");
    assert!(!html.contains("data-livecell-local-time"), "{html}");
    assert!(!html.contains("data-livecell-tz"), "{html}");
}

#[test]
fn date_entry_unix_ms_and_unix_secs_shortcuts_parse_explicit_units() {
    let html = render(
        json!({
            "early_ms": 1_500_i64,
            "str_ms": "2500",
            "secs": 1_788_607_353_i64,
        }),
        |infolist| {
            infolist
                .entry(DateEntry::make("early_ms").unix_ms().utc())
                .entry(DateEntry::make("str_ms").unix_ms().utc())
                .entry(DateEntry::make("secs").unix_secs().utc())
        },
    );
    assert!(
        html.contains("datetime=\"1970-01-01T00:00:01.500Z\""),
        "{html}"
    );
    assert!(
        html.contains("datetime=\"1970-01-01T00:00:02.500Z\""),
        "{html}"
    );
    assert!(html.contains("datetime=\"2026-09-05T11:22:33Z\""), "{html}");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn date_entry_emits_data_livecell_tz_from_viewer_timezone_context() {
    use crate::fly::panel::{
        ACTION_SET_TIMEZONE, MemoryTimezoneStore, Panel, PanelAccess, PanelDefaults,
        TimezoneSwitcher,
    };
    use crate::sdui::{Infolist, LiveComponent, LivecellRuntime, RenderCtx, Viewer};
    use std::sync::Arc;

    struct AllowAll;

    impl PanelAccess for AllowAll {
        async fn allows(
            &self,
            _panel: &str,
            _viewer: &Viewer,
            _path: &str,
        ) -> Result<bool, String> {
            Ok(true)
        }
    }

    #[derive(Default)]
    struct EntryProbe;

    impl LiveComponent for EntryProbe {
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            Infolist::make(json!({"created_at": 1_788_607_353_i64}))
                .entry(DateEntry::make("created_at").viewer_time_zone())
        }
    }

    let runtime = LivecellRuntime::default();
    let store = Arc::new(MemoryTimezoneStore::new());
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .defaults(PanelDefaults::new().timezone("Asia/Calcutta"))
        .timezone_switcher(
            TimezoneSwitcher::new()
                .option("Asia/Dubai", "Asia/Dubai")
                .store(store),
        )
        .page("/entry", "Entry", EntryProbe::default)
        .register(&runtime)
        .expect("register panel");

    let mut test = runtime
        .test("/admin/entry", Viewer::authenticated("alice"))
        .await
        .expect("mount entry");
    let initial = test.html().to_owned();
    assert!(
        initial.contains("data-livecell-tz=\"Asia/Kolkata\""),
        "{initial}"
    );
    assert!(
        initial.contains("title=\"2026-09-05 16:52:33 UTC+05:30\""),
        "{initial}"
    );
    assert!(
        initial.contains("><!--kx:t-->2026-09-05 16:52:33<!--/kx:t--></time>"),
        "{initial}"
    );

    test.call(ACTION_SET_TIMEZONE, vec![json!("Asia/Dubai")])
        .await
        .expect("switch to Asia/Dubai");
    let dubai = test.html().to_owned();
    assert!(dubai.contains("data-livecell-tz=\"Asia/Dubai\""), "{dubai}");
    assert!(
        dubai.contains("datetime=\"2026-09-05T11:22:33Z\""),
        "{dubai}"
    );
    assert!(
        dubai.contains("title=\"2026-09-05 15:22:33 UTC+04:00\""),
        "{dubai}"
    );
    assert!(
        dubai.contains("><!--kx:t-->2026-09-05 15:22:33<!--/kx:t--></time>"),
        "{dubai}"
    );

    test.call(ACTION_SET_TIMEZONE, vec![json!("America/New_York")])
        .await
        .expect("switch timezone");
    assert!(
        test.html()
            .contains("data-livecell-tz=\"America/New_York\""),
        "{}",
        test.html()
    );
    assert!(
        test.html()
            .contains("title=\"2026-09-05 07:22:33 UTC-04:00\""),
        "{}",
        test.html()
    );
}
