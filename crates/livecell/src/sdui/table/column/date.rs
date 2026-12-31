//! 日期列：将 ISO 字符串或 Unix 秒/毫秒整数时间戳渲染成 `<time>`，支持业务时区、相对时间与 hover 完整 UTC 原值。

use super::TableColumn;
use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use crate::sdui::display::render_empty;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::temporal::{DateFormat, TemporalColumnKind, TimestampUnit, date_format_builders};
use crate::sdui::{Lazy, RenderSink, RenderSsr};

/// 日期列。支持 ISO 8601 字符串与 Unix 秒/毫秒整数时间戳；`format_state_using` 覆盖人读文本，`datetime` 覆盖机器读值。
pub struct DateColumn {
    column: Column,
    text: Option<Closure<String>>,
    format: DateFormat,
}

impl DateColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            format: DateFormat::default(),
        }
    }

    date_format_builders!();

    /// 显示相对时间（如 `3 minutes ago`），同时在 hover `title` 保留完整 UTC 原值；无 JS 时降级显示 UTC 文本。
    pub fn relative(mut self) -> Self {
        self.format.relative = true;
        self
    }

    /// 设置 Unix 整数时间戳的解析精度（默认 `TimestampUnit::Auto`）。
    pub fn timestamp_unit(mut self, unit: TimestampUnit) -> Self {
        self.format.timestamp_unit = unit;
        self
    }

    /// 人读文本。闭包上下文以整条记录为求值根，本地化与时区换算由产品在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是归一化后的 ISO 原文；与 `TimelineItem::datetime` 同签名。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.format.datetime = Some(datetime.into_closure());
        self
    }

    /// 只显示日期部分（`YYYY-MM-DD`），`datetime` 属性始终保留完整时刻。
    pub fn date_only(mut self) -> Self {
        self.format.date_only = true;
        self
    }
}

impl TableColumn for DateColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn temporal_kind(&self) -> Option<TemporalColumnKind> {
        if self.format.calendar_date {
            Some(TemporalColumnKind::CalendarDate)
        } else if self.format.viewer_time_zone || self.format.relative {
            Some(TemporalColumnKind::Instant {
                date_only: self.format.date_only,
                unit: self.format.timestamp_unit,
            })
        } else {
            None
        }
    }

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        let raw_state = cell.state();
        let custom_text = self.text.as_ref().map(|text| text.get(cell.ctx()));
        if cell.render_empty_link(custom_text.as_deref().unwrap_or(&raw_state), sink) {
            return;
        }
        if raw_state.is_empty() && custom_text.is_none() {
            render_empty(&cell.display_text(), sink);
            return;
        }
        let display = self
            .format
            .display(cell.ctx(), cell.value(), &raw_state, custom_text);
        // runtime 改写整个 `<time>` 的文字，前后缀因此放在它外面。
        cell.decorated(
            Lazy(|sink: &mut RenderSink<'_>| {
                let column = cell.column();
                if let Some(prefix) = &column.prefix {
                    sink.buf.push_escaped(&prefix.get(cell.ctx()));
                }
                display.render_to(sink);
                if let Some(suffix) = &column.suffix {
                    sink.buf.push_escaped(&suffix.get(cell.ctx()));
                }
            }),
            sink,
        );
    }
}

column_builders!(DateColumn);
column_link_builders!(DateColumn);

#[cfg(all(test, feature = "fly"))]
mod tz_tests {
    use super::DateColumn;
    use crate::fly::panel::{
        ACTION_SET_TIMEZONE, MemoryTimezoneStore, Panel, PanelAccess, PanelDefaults,
        TimezoneSwitcher,
    };
    use crate::sdui::table::column::tests::cell;
    use crate::sdui::{ClosureCtx, LiveComponent, LivecellRuntime, RenderCtx, Viewer};
    use serde_json::json;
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
    struct DateProbe;

    impl LiveComponent for DateProbe {
        fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
            crate::Lazy::new(move |sink| {
                let record = json!({"created_at": "2026-09-05T11:22:33Z"});
                let viewer = cell(
                    &DateColumn::make("created_at").viewer_time_zone(),
                    record.clone(),
                );
                let biz = cell(
                    &DateColumn::make("created_at")
                        .date_only()
                        .viewer_time_zone(),
                    record.clone(),
                );
                let plain = cell(&DateColumn::make("created_at").utc(), record.clone());
                let custom = cell(
                    &DateColumn::make("created_at")
                        .viewer_time_zone()
                        .format_state_using(|_: &ClosureCtx| "刚刚"),
                    record,
                );
                let viewer = crate::PreEscaped(viewer);
                let biz = crate::PreEscaped(biz);
                let plain = crate::PreEscaped(plain);
                let custom = crate::PreEscaped(custom);
                sink.render(crate::view! {
                    <div data-case="viewer">{&viewer}</div>
                    <div data-case="biz">{&biz}</div>
                    <div data-case="plain">{&plain}</div>
                    <div data-case="custom">{&custom}</div>
                });
            })
        }
    }

    #[tokio::test]
    async fn date_column_emits_data_livecell_tz_from_viewer_timezone_context() {
        let runtime = LivecellRuntime::default();
        let store = Arc::new(MemoryTimezoneStore::new());
        Panel::new("admin", "/admin", Arc::new(AllowAll))
            .defaults(PanelDefaults::new().timezone("America/Sao_Paulo"))
            .timezone_switcher(
                TimezoneSwitcher::new()
                    .option("Asia/Dubai", "Asia/Dubai")
                    .store(store),
            )
            .page("/dates", "Dates", DateProbe::default)
            .register(&runtime)
            .expect("register panel");

        let mut test = runtime
            .test("/admin/dates", Viewer::authenticated("alice"))
            .await
            .expect("mount dates");
        let initial = test.html().to_owned();
        assert!(
            initial.contains("data-livecell-local-time=\"datetime\"")
                && initial.contains("data-livecell-tz=\"America/Sao_Paulo\""),
            "{initial}"
        );
        assert!(
            initial.contains("title=\"2026-09-05 08:22:33 UTC-03:00\""),
            "{initial}"
        );
        assert!(initial.contains(">2026-09-05 08:22:33</time>"), "{initial}");
        assert!(
            initial.contains("data-livecell-local-time=\"date\""),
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
        assert!(dubai.contains(">2026-09-05 15:22:33</time>"), "{dubai}");

        test.call(ACTION_SET_TIMEZONE, vec![json!("Asia/Shanghai")])
            .await
            .expect("switch timezone");
        let switched = test.html().to_owned();
        assert!(
            switched.contains("data-livecell-tz=\"Asia/Shanghai\""),
            "{switched}"
        );
        assert!(
            switched.contains("title=\"2026-09-05 19:22:33 UTC+08:00\""),
            "{switched}"
        );
        assert!(
            switched.contains(">2026-09-05 19:22:33</time>"),
            "{switched}"
        );
        let plain_part = switched
            .split("data-case=\"plain\"")
            .nth(1)
            .unwrap()
            .split("data-case=\"custom\"")
            .next()
            .unwrap();
        assert!(!plain_part.contains("data-livecell-tz"), "{plain_part}");
        let custom_part = switched.split("data-case=\"custom\"").nth(1).unwrap();
        assert!(!custom_part.contains("data-livecell-tz"), "{custom_part}");
    }
}
