//! 日面板：按周排版的一个月。日期字段选日是 `$field.select`，日期时间字段是只换日期的 `$field.date`。

use super::{header, CalendarOptions};
use super::{Calendar, CivilDate, CivilMonth, PanelView};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{
    Html, HtmlButton, HtmlDiv, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use serde_json::{json, Value};

impl Calendar {
    fn title(&self, month: CivilMonth) -> String {
        format!("{} {}", self.months[(month.month - 1) as usize], month.year)
    }

    /// 标题是切到月面板的按钮，可见文字仍是当前月份，切换用途放在悬停说明里。
    pub(super) fn days_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        month: CivilMonth,
    ) -> HtmlDiv {
        let title = self
            .view_button(
                ElementKind::CALENDAR_TITLE,
                Value::from(PanelView::months_value(month.year)),
                &self.title(month),
            )
            .aria("live", "polite");
        header(
            self.nav(-1, &options.previous_label.get(ctx)),
            self.switch_title(ctx, options.month_view_label.get(ctx), title),
            self.nav(1, &options.next_label.get(ctx)),
        )
    }

    /// 翻月按钮只画箭头，名字由 `aria-label` 给出。参数只带方向：目标月份由服务端从展示的月份起算，同一次渲染上先后点上一月与下一月会回到原月。
    fn nav(&self, delta: i32, label: &str) -> HtmlButton {
        let action = if delta < 0 {
            crate::sdui::FIELD_PREV
        } else {
            crate::sdui::FIELD_NEXT
        };
        let params = serde_json::to_string(&[format!("{}:month", self.target)])
            .expect("calendar params serialize");
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::CALENDAR_NAV.default_classes())
            .aria("label", label)
            .data("livecell-click", action)
            .data("livecell-params", params)
            .child(super::icons::step(delta < 0))
    }

    pub(super) fn days_grid(&self, month: CivilMonth) -> HtmlTable {
        let head = HtmlThead::new().child(HtmlTr::new().children((0..7).map(|column| {
            let index = ((self.first_column + column) % 7) as usize;
            HtmlTh::new()
                .scope("col")
                .class(ElementKind::CALENDAR_WEEKDAY.default_classes())
                .child(Html::text(&self.weekdays[index]))
                .to_html()
        })));
        HtmlTable::new()
            .class(ElementKind::CALENDAR_GRID.default_classes())
            .aria("label", self.title(month))
            .child(head)
            .child(HtmlTbody::new().children(self.weeks(month)))
    }

    fn weeks(&self, month: CivilMonth) -> Vec<Html> {
        let first = month.day(1).map(CivilDate::weekday).unwrap_or(0);
        let lead = (first + 7 - self.first_column) % 7;
        let mut cells: Vec<Html> = (0..lead).map(|_| blank()).collect();
        cells.extend((1..=month.length()).map(|day| self.cell(month, day)));
        while !cells.len().is_multiple_of(7) {
            cells.push(blank());
        }
        cells
            .chunks(7)
            .map(|week| HtmlTr::new().children(week.to_vec()).to_html())
            .collect()
    }

    fn cell(&self, month: CivilMonth, day: u32) -> Html {
        let Some(date) = month.day(day) else {
            return blank();
        };
        let iso = date.iso();
        let selected = self.selected == Some(date);
        let blocked = self.min.is_some_and(|min| date < min)
            || self.max.is_some_and(|max| date > max)
            || self.disabled.iter().any(|entry| entry == &iso);
        // 日期时间字段选日只发日期：时刻由服务端取应用那一刻的值，展示的时刻只在当前值没有时刻时兜底。
        let (action, params, label) = match &self.time {
            Some(time) => (
                crate::sdui::FIELD_DATE,
                json!([self.target, iso, time]),
                format!("{iso}T{time}"),
            ),
            None => (
                crate::sdui::FIELD_SELECT,
                json!([self.target, iso]),
                iso.clone(),
            ),
        };
        let mut button = HtmlButton::new()
            .r#type("button")
            .class(ElementKind::CALENDAR_DAY.default_classes())
            .aria("selected", if selected { "true" } else { "false" })
            .child(Html::text(&day.to_string()));
        if blocked {
            button = button.disabled();
        } else {
            button = button
                .data("kxed-date", &iso)
                .data("livecell-click", action)
                .data("livecell-params", params.to_string())
                .data("livecell-label", label);
            if self.close_on_select {
                button = button.attr("x-on:click", "open = false");
            }
        }
        HtmlTd::new()
            .class(ElementKind::CALENDAR_CELL.default_classes())
            .child(button)
            .to_html()
    }
}

pub(super) fn blank() -> Html {
    HtmlTd::new()
        .class(ElementKind::CALENDAR_CELL.default_classes())
        .to_html()
}
