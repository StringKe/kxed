//! 月面板与年面板。字段粒度等于面板粒度时格子直接选值，比面板更细时格子下钻到下一级面板。
//! 年面板按十年页排出 12 格，首尾两格属于相邻十年，带 `data-kxed-outside` 标记。

use super::days::render_blank;
use super::{
    render_header, render_static_title, Calendar, CalendarLevel, CalendarOptions, CivilMonth,
};
use crate::sdui::fields::native::level::{decade_start, PanelView};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{render_to_string, write_el, AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;

/// 月、年格沿用日格的外观，另带一个 class 放宽格高。
const CALENDAR_PERIOD: ElementKind = ElementKind::new("kxed-calendar-day kxed-calendar-period");
const FIRST_YEAR: i32 = 1;
const LAST_YEAR: i32 = 9999;

impl Calendar {
    pub(super) fn render_months_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        year: i32,
        sink: &mut RenderSink<'_>,
    ) {
        let prev_target = (year - 1).clamp(FIRST_YEAR, LAST_YEAR);
        let next_target = (year + 1).clamp(FIRST_YEAR, LAST_YEAR);
        let prev_label = options.previous_year_label.get(ctx);
        let next_label = options.next_year_label.get(ctx);
        let title_attrs = self
            .view_button_attrs(
                ElementKind::CALENDAR_TITLE,
                Value::from(PanelView::years_value(year)),
            )
            .aria("live", "polite");
        let title_html = render_to_string(|s| {
            write_el(s, "button", &title_attrs, |s| {
                s.buf.push_escaped(&format!("{year:04}"));
            });
        });
        let switch_purpose = options.year_view_label.get(ctx);
        render_header(
            sink,
            |s| {
                self.render_step_button(
                    true,
                    Value::from(PanelView::months_value(prev_target)),
                    &prev_label,
                    s,
                );
            },
            |s| self.render_switch_title(ctx, switch_purpose, title_html, s),
            |s| {
                self.render_step_button(
                    false,
                    Value::from(PanelView::months_value(next_target)),
                    &next_label,
                    s,
                );
            },
        );
    }

    pub(super) fn render_months_grid(&self, year: i32, sink: &mut RenderSink<'_>) {
        let cells: Vec<String> = (1..=12)
            .map(|number| {
                render_to_string(|s| match CivilMonth::new(year, number) {
                    Some(month) => self.render_month_cell(month, s),
                    None => render_blank(s),
                })
            })
            .collect();
        render_grid(&format!("{year:04}"), &cells, sink);
    }

    fn render_month_cell(&self, month: CivilMonth, sink: &mut RenderSink<'_>) {
        let ordinal = month.ordinal();
        let blocked = self
            .min
            .is_some_and(|min| ordinal < CivilMonth::of(min).ordinal())
            || self
                .max
                .is_some_and(|max| ordinal > CivilMonth::of(max).ordinal());
        let selected = self.selected.map(CivilMonth::of) == Some(month);
        let content = &self.months[(month.month - 1) as usize];
        let attrs = if self.level == CalendarLevel::Month {
            let value = format!("{:04}-{:02}", month.year, month.month);
            self.pick_button_attrs(CALENDAR_PERIOD, &value, selected, blocked)
        } else {
            self.drill_attrs(Value::from(ordinal), selected, blocked)
        };
        let td_attrs = AttrBag::new().class(ElementKind::CALENDAR_CELL.default_classes());
        write_el(sink, "td", &td_attrs, |s| {
            write_el(s, "button", &attrs, |s| {
                s.buf.push_escaped(content);
            });
        });
    }

    pub(super) fn render_years_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        year: i32,
        sink: &mut RenderSink<'_>,
    ) {
        let start = decade_start(year);
        let prev_first = (start - 10).clamp(FIRST_YEAR, LAST_YEAR);
        let next_first = (start + 10).clamp(FIRST_YEAR, LAST_YEAR);
        let prev_label = options.previous_decade_label.get(ctx);
        let next_label = options.next_decade_label.get(ctx);
        let title = decade_label(start);
        render_header(
            sink,
            |s| {
                self.render_step_button(
                    true,
                    Value::from(PanelView::years_value(prev_first)),
                    &prev_label,
                    s,
                );
            },
            |s| render_static_title(&title, s),
            |s| {
                self.render_step_button(
                    false,
                    Value::from(PanelView::years_value(next_first)),
                    &next_label,
                    s,
                );
            },
        );
    }

    pub(super) fn render_years_grid(&self, year: i32, sink: &mut RenderSink<'_>) {
        let start = decade_start(year);
        let cells: Vec<String> = (start - 1..=start + 10)
            .map(|entry| {
                render_to_string(|s| {
                    if (FIRST_YEAR..=LAST_YEAR).contains(&entry) {
                        self.render_year_cell(entry, entry < start || entry > start + 9, s);
                    } else {
                        render_blank(s);
                    }
                })
            })
            .collect();
        render_grid(&decade_label(start), &cells, sink);
    }

    fn render_year_cell(&self, year: i32, outside: bool, sink: &mut RenderSink<'_>) {
        let blocked = self.min.is_some_and(|min| year < min.year)
            || self.max.is_some_and(|max| year > max.year);
        let selected = self.selected.is_some_and(|date| date.year == year);
        let content = format!("{year:04}");
        let mut attrs = if self.level == CalendarLevel::Year {
            self.pick_button_attrs(CALENDAR_PERIOD, &content, selected, blocked)
        } else {
            self.drill_attrs(Value::from(PanelView::months_value(year)), selected, blocked)
        };
        if outside {
            attrs = attrs.data("kxed-outside", "true");
        }
        let td_attrs = AttrBag::new().class(ElementKind::CALENDAR_CELL.default_classes());
        write_el(sink, "td", &td_attrs, |s| {
            write_el(s, "button", &attrs, |s| {
                s.buf.push_escaped(&content);
            });
        });
    }

    /// 下钻按钮只改面板状态，不改字段值；越界的整月或整年同样不可进入。
    fn drill_attrs(&self, value: Value, selected: bool, blocked: bool) -> AttrBag {
        let attrs = if blocked {
            AttrBag::new()
                .attr("type", "button")
                .class(CALENDAR_PERIOD.default_classes())
                .boolean("disabled", true)
        } else {
            self.view_button_attrs(CALENDAR_PERIOD, value)
        };
        attrs.aria("selected", if selected { "true" } else { "false" })
    }
}

fn decade_label(start: i32) -> String {
    format!(
        "{:04}-{:04}",
        start.max(FIRST_YEAR),
        (start + 9).min(LAST_YEAR)
    )
}

/// 月、年面板都是 4 行 3 列。
fn render_grid(label: &str, cells: &[String], sink: &mut RenderSink<'_>) {
    let table_attrs = AttrBag::new()
        .class(ElementKind::CALENDAR_GRID.default_classes())
        .aria("label", label);
    write_el(sink, "table", &table_attrs, |s| {
        write_el(s, "tbody", &AttrBag::new(), |s| {
            for row in cells.chunks(3) {
                write_el(s, "tr", &AttrBag::new(), |s| {
                    for cell in row {
                        s.buf.push_raw(cell);
                    }
                });
            }
        });
    });
}
