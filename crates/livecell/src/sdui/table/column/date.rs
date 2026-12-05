//! 日期列：把日期取值渲染成 `<time>`。schema 层不解析日期也不带区域设置与时区库，人读文本由调用方的闭包给出，机器读值留在 `datetime` 属性里；按查看者时区显示由浏览器 runtime 换算。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::value::standard_date_time;
use crate::sdui::{Html, HtmlTime, ToHtml};

/// 日期列。`format_state_using` 给人读文本，`datetime` 给机器读值；
/// 两者都不设置时取值原样进 `datetime`，ISO 8601 取值的展示文本改写成 `YYYY-MM-DD HH:mm:ss`。
pub struct DateColumn {
    column: Column,
    text: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    date_only: bool,
    viewer_time_zone: bool,
}

impl DateColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            datetime: None,
            date_only: false,
            viewer_time_zone: false,
        }
    }

    /// 按查看者的时区显示：服务端照常写 UTC 文本，浏览器 runtime 把带 `Z` 或时差的 `datetime` 换算成本地时间，不带时区的取值与 JS 未执行时保留 UTC 文本。`format_state_using` 给出的文本是产品自己的写法，不换算。
    pub fn viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = true;
        self
    }

    /// 按业务时区显示：与 `viewer_time_zone` 共用 `<time>` 标记并在存在 `ViewerTimezone::current()` 时输出 `data-livecell-tz`。
    pub fn business_time_zone(self) -> Self {
        self.viewer_time_zone()
    }

    /// 人读文本。闭包上下文以整条记录为求值根，本地化与时区换算由产品在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是记录原文；与 `TimelineItem::datetime` 同签名。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.datetime = Some(datetime.into_closure());
        self
    }

    /// 只显示 ISO 8601 取值里的日期部分。它是纯字符串裁剪，不解析日期也不换算时区，因此不含 `T` 的取值原样通过，`datetime` 属性始终保留完整原文。
    pub fn date_only(mut self) -> Self {
        self.date_only = true;
        self
    }
}

impl TableColumn for DateColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let state = cell.state();
        if state.is_empty() && self.text.is_none() {
            return cell.decorated(Html::text(&cell.display_text()));
        }
        let raw = match &self.text {
            Some(text) => text.get(cell.ctx()),
            None if self.date_only => split_date(&state).to_string(),
            None => standard_date_time(&state),
        };
        let machine = match &self.datetime {
            Some(datetime) => datetime.get(cell.ctx()),
            None => state,
        };
        let localized = self.viewer_time_zone && self.text.is_none() && !machine.is_empty();
        let mut element = HtmlTime::new();
        // 空 datetime 属性不是合法的日期串，缺值时只留文本。
        if !machine.is_empty() {
            element = element.datetime(machine);
        }
        if !localized {
            let body = element
                .child(Html::text(&cell.decorated_text(&raw)))
                .to_html();
            return cell.decorated(body);
        }
        // runtime 改写整个 `<time>` 的文字，前后缀因此放在它外面。
        let style = if self.date_only { "date" } else { "datetime" };
        let mut time = element.data("livecell-local-time", style);
        if let Some(tz) = current_viewer_tz() {
            time = time.data("livecell-tz", tz);
        }
        let time = time.child(Html::text(&raw)).to_html();
        let column = cell.column();
        let affix = |slot: &Option<Closure<String>>| {
            slot.as_ref().map(|text| Html::text(&text.get(cell.ctx())))
        };
        let parts = affix(&column.prefix)
            .into_iter()
            .chain([time])
            .chain(affix(&column.suffix));
        cell.decorated(Html::fragment(parts))
    }
}

/// ISO 8601 的日期与时间以 `T` 分隔。空格分隔的变体同样常见，两个分隔符都认。
fn split_date(state: &str) -> &str {
    match state.split_once(['T', ' ']) {
        Some((date, _)) => date,
        None => state,
    }
}

#[cfg(feature = "fly")]
fn current_viewer_tz() -> Option<String> {
    let tz = crate::fly::panel::ViewerTimezone::current();
    let iana = tz.as_str();
    (!iana.is_empty()).then(|| iana.to_owned())
}

#[cfg(not(feature = "fly"))]
fn current_viewer_tz() -> Option<String> {
    None
}

column_builders!(DateColumn);
column_link_builders!(DateColumn);

#[cfg(all(test, feature = "fly"))]
mod tz_tests {
    use super::DateColumn;
    use crate::fly::panel::{
        MemoryTimezoneStore, Panel, PanelAccess, PanelDefaults, TimezoneSwitcher,
        ACTION_SET_TIMEZONE,
    };
    use crate::sdui::table::column::tests::cell;
    use crate::sdui::{ClosureCtx, Html, LiveComponent, LivecellRuntime, RenderCtx, Viewer};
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
        fn render(&self, _ctx: RenderCtx<'_>) -> Html {
            let record = json!({"created_at": "2026-09-05T11:22:33Z"});
            let viewer = cell(
                &DateColumn::make("created_at").viewer_time_zone(),
                record.clone(),
            );
            let biz = cell(
                &DateColumn::make("created_at")
                    .date_only()
                    .business_time_zone(),
                record.clone(),
            );
            let plain = cell(&DateColumn::make("created_at"), record.clone());
            let custom = cell(
                &DateColumn::make("created_at")
                    .viewer_time_zone()
                    .format_state_using(|_: &ClosureCtx| "刚刚"),
                record,
            );
            Html::dangerously_from_raw(format!(
                "<div data-case=\"viewer\">{viewer}</div>\
                 <div data-case=\"biz\">{biz}</div>\
                 <div data-case=\"plain\">{plain}</div>\
                 <div data-case=\"custom\">{custom}</div>"
            ))
        }
    }

    #[tokio::test]
    async fn date_column_emits_data_livecell_tz_from_viewer_timezone_context() {
        let runtime = LivecellRuntime::default();
        let store = Arc::new(MemoryTimezoneStore::new());
        Panel::new("admin", "/admin", Arc::new(AllowAll))
            .defaults(PanelDefaults::new().timezone("America/Sao_Paulo"))
            .timezone_switcher(TimezoneSwitcher::new().store(store))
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
            initial.contains("data-livecell-local-time=\"date\""),
            "{initial}"
        );

        // 顶栏切换业务时区后，DateColumn 立即联动更新 data-livecell-tz。
        test.call(ACTION_SET_TIMEZONE, vec![json!("Asia/Shanghai")])
            .await
            .expect("switch timezone");
        let switched = test.html().to_owned();
        assert!(
            switched.contains("data-livecell-tz=\"Asia/Shanghai\""),
            "{switched}"
        );
        // 未启用时区或自定义格式化时，对应列不输出 data-livecell-tz。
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
