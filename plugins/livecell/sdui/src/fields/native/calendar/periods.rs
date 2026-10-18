//! 月面板与年面板。字段粒度等于面板粒度时格子直接选值，比面板更细时格子下钻到下一级面板。
//! 年面板按 Ant Design 的十年页排出 12 格，首尾两格属于相邻十年，带 `data-kxed-outside` 标记。

use super::days::blank;
use super::{
    header, static_title, switch_title, Calendar, CalendarLevel, CalendarOptions, CivilMonth,
};
use crate::fields::native::level::{decade_start, PanelView};
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlButton, HtmlDiv, HtmlTable, HtmlTbody, HtmlTd, HtmlTr, ToHtml};
use serde_json::Value;

/// 月、年格沿用日格的外观，另带一个 class 放宽格高。
const CALENDAR_PERIOD: ElementKind = ElementKind::new("kxed-calendar-day kxed-calendar-period");
const FIRST_YEAR: i32 = 1;
const LAST_YEAR: i32 = 9999;

impl Calendar {
    pub(super) fn months_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        year: i32,
    ) -> HtmlDiv {
        let step = |delta: i32, label: &str| {
            let target = (year + delta).clamp(FIRST_YEAR, LAST_YEAR);
            self.view_button(
                ElementKind::CALENDAR_NAV,
                Value::from(PanelView::months_value(target)),
                &format!("{target:04}"),
            )
            .aria("label", label)
        };
        let title = self
            .view_button(
                ElementKind::CALENDAR_TITLE,
                Value::from(PanelView::years_value(year)),
                &format!("{year:04}"),
            )
            .aria("live", "polite");
        header(
            step(-1, &options.previous_year_label.get(ctx)),
            switch_title(ctx, options.year_view_label.get(ctx), title),
            step(1, &options.next_year_label.get(ctx)),
        )
    }

    pub(super) fn months_grid(&self, year: i32) -> HtmlTable {
        let cells = (1..=12).map(|number| match CivilMonth::new(year, number) {
            Some(month) => self.month_cell(month),
            None => blank(),
        });
        grid(&format!("{year:04}"), cells.collect())
    }

    fn month_cell(&self, month: CivilMonth) -> Html {
        let ordinal = month.ordinal();
        let blocked = self
            .min
            .is_some_and(|min| ordinal < CivilMonth::of(min).ordinal())
            || self
                .max
                .is_some_and(|max| ordinal > CivilMonth::of(max).ordinal());
        let selected = self.selected.map(CivilMonth::of) == Some(month);
        let content = &self.months[(month.month - 1) as usize];
        let button = if self.level == CalendarLevel::Month {
            let value = format!("{:04}-{:02}", month.year, month.month);
            self.pick_button(CALENDAR_PERIOD, content, &value, selected, blocked)
        } else {
            self.drill(Value::from(ordinal), content, selected, blocked)
        };
        cell(button.to_html())
    }

    pub(super) fn years_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        year: i32,
    ) -> HtmlDiv {
        let start = decade_start(year);
        let step = |delta: i32, label: &str| {
            let first = (start + delta).clamp(FIRST_YEAR, LAST_YEAR);
            let range = decade_label(decade_start(first));
            self.view_button(
                ElementKind::CALENDAR_NAV,
                Value::from(PanelView::years_value(first)),
                &range,
            )
            .aria("label", label)
        };
        header(
            step(-10, &options.previous_decade_label.get(ctx)),
            static_title(&decade_label(start)),
            step(10, &options.next_decade_label.get(ctx)),
        )
    }

    pub(super) fn years_grid(&self, year: i32) -> HtmlTable {
        let start = decade_start(year);
        let cells = (start - 1..=start + 10).map(|entry| {
            if (FIRST_YEAR..=LAST_YEAR).contains(&entry) {
                self.year_cell(entry, entry < start || entry > start + 9)
            } else {
                blank()
            }
        });
        grid(&decade_label(start), cells.collect())
    }

    fn year_cell(&self, year: i32, outside: bool) -> Html {
        let blocked = self.min.is_some_and(|min| year < min.year)
            || self.max.is_some_and(|max| year > max.year);
        let selected = self.selected.is_some_and(|date| date.year == year);
        let content = format!("{year:04}");
        let mut button = if self.level == CalendarLevel::Year {
            self.pick_button(CALENDAR_PERIOD, &content, &content, selected, blocked)
        } else {
            self.drill(
                Value::from(PanelView::months_value(year)),
                &content,
                selected,
                blocked,
            )
        };
        if outside {
            button = button.data("kxed-outside", "true");
        }
        cell(button.to_html())
    }

    /// 下钻按钮只改面板状态，不改字段值；越界的整月或整年同样不可进入。
    fn drill(&self, value: Value, content: &str, selected: bool, blocked: bool) -> HtmlButton {
        let button = if blocked {
            HtmlButton::new()
                .r#type("button")
                .class(CALENDAR_PERIOD.default_classes())
                .child(Html::text(content))
                .disabled()
        } else {
            self.view_button(CALENDAR_PERIOD, value, content)
        };
        button.aria("selected", if selected { "true" } else { "false" })
    }
}

fn decade_label(start: i32) -> String {
    format!(
        "{:04}-{:04}",
        start.max(FIRST_YEAR),
        (start + 9).min(LAST_YEAR)
    )
}

fn cell(content: Html) -> Html {
    HtmlTd::new()
        .class(ElementKind::CALENDAR_CELL.default_classes())
        .child(content)
        .to_html()
}

/// 月、年面板都是 4 行 3 列，与 Ant Design 的面板排布一致。
fn grid(label: &str, cells: Vec<Html>) -> HtmlTable {
    let rows = cells
        .chunks(3)
        .map(|row| HtmlTr::new().children(row.to_vec()).to_html());
    HtmlTable::new()
        .class(ElementKind::CALENDAR_GRID.default_classes())
        .aria("label", label)
        .child(HtmlTbody::new().children(rows))
}
