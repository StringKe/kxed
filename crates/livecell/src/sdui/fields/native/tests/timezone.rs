//! `DatePicker` / `DateTimePicker` 时区双向转换合同测试（含 `@alpinejs/csp` 子集校验、DST 边界与存量兼容）。

use super::{CalendarLevel, DatePicker, DateTimePicker, render};
use crate::sdui::Dehydrator;
use serde_json::json;

#[test]
fn datetime_picker_explicit_time_zone_round_trips_utc_and_local() {
    let make = || {
        DateTimePicker::make("scheduled_at")
            .time_zone("Asia/Shanghai")
            .with_seconds()
    };

    // 渲染：UTC 11:22:33Z 回显为上海 19:22:33，且根节点带 data-livecell-tz
    let html = render(json!({"scheduled_at": "2026-09-05T11:22:33Z"}), make());
    assert!(html.contains("value=\"2026-09-05T19:22:33\""), "{html}");
    assert!(
        html.contains("data-livecell-tz=\"Asia/Shanghai\""),
        "{html}"
    );

    // 用户编辑后 store 里是本地无时区串：重渲染不二次偏移
    let edited = render(json!({"scheduled_at": "2026-09-05T20:15:00"}), make());
    assert!(edited.contains("value=\"2026-09-05T20:15:00\""), "{edited}");

    // 提交反水合：本地墙钟转回 UTC；未改动的 UTC 串幂等不变；空值与非法串原样保留
    let field = make();
    let dehydrator = Dehydrator::new().field(&field);
    let submitted = dehydrator.apply(&json!({"scheduled_at": "2026-09-05T20:15:00"}));
    assert_eq!(submitted["scheduled_at"], "2026-09-05T12:15:00Z");

    let untouched = dehydrator.apply(&json!({"scheduled_at": "2026-09-05T11:22:33Z"}));
    assert_eq!(untouched["scheduled_at"], "2026-09-05T11:22:33Z");

    let invalid = dehydrator.apply(&json!({"scheduled_at": "not-a-date"}));
    assert_eq!(invalid["scheduled_at"], "not-a-date");
}

#[test]
fn date_picker_converts_day_level_and_skips_month_or_year_level() {
    let html = render(
        json!({"biz_date": "2026-09-05T20:00:00Z"}),
        DatePicker::make("biz_date").time_zone("Asia/Shanghai"),
    );
    assert!(html.contains("value=\"2026-09-06\""), "{html}");
    assert!(
        html.contains("data-livecell-tz=\"Asia/Shanghai\""),
        "{html}"
    );

    let day = DatePicker::make("biz_date").time_zone("Asia/Shanghai");
    let dehydrator = Dehydrator::new().field(&day);
    let submitted = dehydrator.apply(&json!({"biz_date": "2026-09-06"}));
    assert_eq!(submitted["biz_date"], "2026-09-05T16:00:00Z");

    // Month / Year 级别无论链式调用顺序如何，渲染与提交均跳过时区换算
    let m_html = render(
        json!({"m1": "2026-09"}),
        DatePicker::make("m1")
            .viewer_time_zone()
            .level(CalendarLevel::Month),
    );
    assert!(!m_html.contains("data-livecell-tz"), "{m_html}");
    let month_a = DatePicker::make("m1")
        .viewer_time_zone()
        .level(CalendarLevel::Month);
    let month_b = DatePicker::make("m2")
        .level(CalendarLevel::Month)
        .time_zone("Asia/Shanghai");
    let year = DatePicker::make("y1")
        .time_zone("Asia/Shanghai")
        .level(CalendarLevel::Year);

    let d = Dehydrator::new()
        .field(&month_a)
        .field(&month_b)
        .field(&year);
    let out = d.apply(&json!({"m1": "2026-09", "m2": "2026-09", "y1": "2026"}));
    assert_eq!(out["m1"], "2026-09");
    assert_eq!(out["m2"], "2026-09");
    assert_eq!(out["y1"], "2026");
}

#[test]
fn plain_picker_without_timezone_keeps_legacy_behavior() {
    let html = render(
        json!({"plain_at": "2026-09-05T11:22:33Z"}),
        DateTimePicker::make("plain_at"),
    );
    assert!(html.contains("value=\"2026-09-05T11:22:33Z\""), "{html}");
    assert!(!html.contains("data-livecell-tz"), "{html}");

    let plain = DateTimePicker::make("plain_at");
    let dehydrator = Dehydrator::new().field(&plain);
    let out = dehydrator.apply(&json!({"plain_at": "2026-09-05T11:22"}));
    assert_eq!(out["plain_at"], "2026-09-05T11:22");
}

#[test]
fn datetime_picker_dst_gap_and_fold_dehydrate_predictably() {
    let field = DateTimePicker::make("at").time_zone("America/New_York");
    let dehydrator = Dehydrator::new().field(&field);
    // 2026-03-08 02:30 春跳不存在时刻 -> 顺延至 03:30 EDT = 07:30Z
    let gap = dehydrator.apply(&json!({"at": "2026-03-08T02:30"}));
    assert_eq!(gap["at"], "2026-03-08T07:30:00Z");
    // 2026-11-01 01:30 秋回重复时刻 -> 取早 EDT = 05:30Z
    let fold = dehydrator.apply(&json!({"at": "2026-11-01T01:30"}));
    assert_eq!(fold["at"], "2026-11-01T05:30:00Z");
}

#[cfg(feature = "fly")]
#[tokio::test]
async fn picker_follows_panel_viewer_timezone_and_updates_on_switch() {
    use crate::fly::panel::{
        ACTION_SET_TIMEZONE, MemoryTimezoneStore, Panel, PanelAccess, PanelDefaults,
        TimezoneSwitcher,
    };
    use crate::sdui::{
        ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, LiveComponent, LiveResult,
        LivecellRuntime, RenderCtx, RenderOperation, SchemaComponent, Viewer,
    };
    use std::collections::BTreeMap;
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
    struct FormProbe {
        saved_utc: String,
    }

    impl LiveComponent for FormProbe {
        async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
            if event.target == "submit" {
                if let ComponentOperation::Call { params, .. } = event.operation {
                    let field = DateTimePicker::make("at").viewer_time_zone();
                    let out = Dehydrator::new().field(&field).apply(&json!({
                        "at": params.first().and_then(|v| v.as_str()).unwrap_or("")
                    }));
                    self.saved_utc = out["at"].as_str().unwrap_or("").to_owned();
                }
            }
            Ok(())
        }

        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::Lazy::new(move |sink| {
                let errors = BTreeMap::new();
                let state = json!({"at": "2026-09-05T11:22:00Z"});
                let viewer = Viewer::anonymous();
                let cctx = ClosureCtx::for_render(
                    &errors,
                    &state,
                    &viewer,
                    RenderOperation::Direct,
                    false,
                );
                sink.render(crate::sdui::view! {
                    <div data-saved={&self.saved_utc}>
                        {crate::sdui::Lazy::new(|s| {
                            DateTimePicker::make("at")
                                .viewer_time_zone()
                                .render_schema(&cctx, s);
                        })}
                    </div>
                });
            })
        }
    }

    let runtime = LivecellRuntime::default();
    let store = Arc::new(MemoryTimezoneStore::new());
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .defaults(PanelDefaults::new().timezone("Asia/Shanghai"))
        .timezone_switcher(TimezoneSwitcher::new().store(store))
        .page("/form", "Form", FormProbe::default)
        .register(&runtime)
        .expect("register panel");

    let mut test = runtime
        .test("/admin/form", Viewer::authenticated("alice"))
        .await
        .expect("mount form");
    assert!(
        test.html().contains("value=\"2026-09-05T19:22\"")
            && test.html().contains("data-livecell-tz=\"Asia/Shanghai\""),
        "{}",
        test.html()
    );

    // 切换顶栏时区为纽约（夏令时 EDT = UTC-4）：11:22Z -> 07:22
    test.call(ACTION_SET_TIMEZONE, vec![json!("America/New_York")])
        .await
        .expect("switch tz");
    assert!(
        test.html().contains("value=\"2026-09-05T07:22\"")
            && test
                .html()
                .contains("data-livecell-tz=\"America/New_York\""),
        "{}",
        test.html()
    );

    // 在纽约时区提交 09:00 -> 后端自动转为 13:00:00Z
    test.call("submit", vec![json!("2026-09-05T09:00")])
        .await
        .expect("submit");
    assert!(
        test.html().contains("data-saved=\"2026-09-05T13:00:00Z\""),
        "{}",
        test.html()
    );
}
