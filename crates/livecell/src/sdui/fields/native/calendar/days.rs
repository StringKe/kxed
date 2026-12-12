//! 日面板：按周排版的一个月。日期字段选日是 `$field.select`，日期时间字段是只换日期的 `$field.date`。

use super::{render_header, CalendarOptions};
use super::{Calendar, CivilDate, CivilMonth, PanelView};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{render_to_string, write_el, AttrBag, AttrBagExt, RenderSink, RenderSsr};
use serde_json::{json, Value};

impl Calendar {
    fn title(&self, month: CivilMonth) -> String {
        format!("{} {}", self.months[(month.month - 1) as usize], month.year)
    }

    /// 标题是切到月面板的按钮，可见文字仍是当前月份，切换用途放在悬停说明里。
    pub(super) fn render_days_header(
        &self,
        ctx: &ClosureCtx<'_>,
        options: &CalendarOptions,
        month: CivilMonth,
        sink: &mut RenderSink<'_>,
    ) {
        let title_label = self.title(month);
        let title_attrs = self
            .view_button_attrs(
                ElementKind::CALENDAR_TITLE,
                Value::from(PanelView::months_value(month.year)),
            )
            .aria("live", "polite");
        let title_html = render_to_string(|s| {
            write_el(s, "button", &title_attrs, |s| {
                s.buf.push_escaped(&title_label);
            });
        });
        let prev_label = options.previous_label.get(ctx);
        let next_label = options.next_label.get(ctx);
        let switch_purpose = options.month_view_label.get(ctx);
        render_header(
            sink,
            |s| self.render_nav(-1, &prev_label, s),
            |s| self.render_switch_title(ctx, switch_purpose, title_html, s),
            |s| self.render_nav(1, &next_label, s),
        );
    }

    /// 翻月按钮只画箭头，名字由 `aria-label` 给出。参数只带方向：目标月份由服务端从展示的月份起算，同一次渲染上先后点上一月与下一月会回到原月。
    fn render_nav(&self, delta: i32, label: &str, sink: &mut RenderSink<'_>) {
        let action = if delta < 0 {
            crate::sdui::FIELD_PREV
        } else {
            crate::sdui::FIELD_NEXT
        };
        let params = serde_json::to_string(&[format!("{}:month", self.target)])
            .expect("calendar params serialize");
        let attrs = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::CALENDAR_NAV.default_classes())
            .aria("label", label)
            .data("livecell-click", action)
            .data("livecell-params", params);
        write_el(sink, "button", &attrs, |s| {
            super::icons::step(delta < 0).render_to(s);
        });
    }

    pub(super) fn render_days_grid(&self, month: CivilMonth, sink: &mut RenderSink<'_>) {
        let table_attrs = AttrBag::new()
            .class(ElementKind::CALENDAR_GRID.default_classes())
            .aria("label", self.title(month));
        let th_attrs = AttrBag::new()
            .attr("scope", "col")
            .class(ElementKind::CALENDAR_WEEKDAY.default_classes());
        write_el(sink, "table", &table_attrs, |s| {
            write_el(s, "thead", &AttrBag::new(), |s| {
                write_el(s, "tr", &AttrBag::new(), |s| {
                    for column in 0..7 {
                        let index = ((self.first_column + column) % 7) as usize;
                        write_el(s, "th", &th_attrs, |s| {
                            s.buf.push_escaped(&self.weekdays[index]);
                        });
                    }
                });
            });
            write_el(s, "tbody", &AttrBag::new(), |s| {
                self.render_weeks(month, s);
            });
        });
    }

    fn render_weeks(&self, month: CivilMonth, sink: &mut RenderSink<'_>) {
        let first = month.day(1).map(CivilDate::weekday).unwrap_or(0);
        let lead = (first + 7 - self.first_column) % 7;
        let mut slots: Vec<Option<u32>> = vec![None; lead as usize];
        slots.extend((1..=month.length()).map(Some));
        while !slots.len().is_multiple_of(7) {
            slots.push(None);
        }
        for week in slots.chunks(7) {
            write_el(sink, "tr", &AttrBag::new(), |s| {
                for slot in week {
                    match slot {
                        Some(day) => self.render_cell(month, *day, s),
                        None => render_blank(s),
                    }
                }
            });
        }
    }

    fn render_cell(&self, month: CivilMonth, day: u32, sink: &mut RenderSink<'_>) {
        let Some(date) = month.day(day) else {
            render_blank(sink);
            return;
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
        let mut button = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::CALENDAR_DAY.default_classes())
            .aria("selected", if selected { "true" } else { "false" });
        if blocked {
            button = button.boolean("disabled", true);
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
        let td_attrs = AttrBag::new().class(ElementKind::CALENDAR_CELL.default_classes());
        write_el(sink, "td", &td_attrs, |s| {
            write_el(s, "button", &button, |s| {
                s.buf.push_escaped(&day.to_string());
            });
        });
    }
}

pub(super) fn render_blank(sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new().class(ElementKind::CALENDAR_CELL.default_classes());
    write_el(sink, "td", &attrs, |_| {});
}
