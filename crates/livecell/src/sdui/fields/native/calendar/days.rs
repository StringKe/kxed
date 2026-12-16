//! 日面板：按周排版的一个月。日期字段选日是 `$field.select`（即时生效的日期字段走 `field:` 更新），日期时间字段是只换日期的 `$field.date`。

use super::{render_header, CalendarOptions};
use super::{Calendar, CivilDate, CivilMonth, PanelView};
use crate::sdui::fields::native::civil;
use crate::sdui::fields::native::picker_input::{tab_stop, tabindex};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsrExt};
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
        let title_html = view! {
            <button ..title_attrs>{&title_label}</button>
        }
        .render_to_string();
        let prev_label = options.previous_label.get(ctx);
        let next_label = options.next_label.get(ctx);
        let switch_purpose = options.month_view_label.get(ctx);
        render_header(
            sink,
            |s| self.render_nav(-1, &prev_label, s),
            |s| self.render_switch_title(ctx, &switch_purpose, &title_html, s),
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
        sink.render(view! {
            <button
                type="button"
                class={ElementKind::CALENDAR_NAV.default_classes()}
                aria-label={label}
                data-livecell-click={action}
                data-livecell-params={&params}
            >
                {super::icons::step(delta < 0)}
            </button>
        });
    }

    pub(super) fn render_days_grid(&self, month: CivilMonth, sink: &mut RenderSink<'_>) {
        let title = self.title(month);
        let stop = tab_stop(
            (1..=month.length())
                .filter_map(|day| month.day(day))
                .map(|date| (date, self.day_blocked(date))),
            self.selected,
            Some(civil::today()),
        );
        let columns: Vec<(u32, &str)> = (0..7)
            .map(|column| {
                let index = ((self.first_column + column) % 7) as usize;
                (column, self.weekdays[index].as_str())
            })
            .collect();
        sink.render(view! {
            <table class={ElementKind::CALENDAR_GRID.default_classes()} aria-label={&title}>
                <thead>
                    <tr>
                        @for (col, weekday) in &columns key=*col {
                            <th scope="col" class={ElementKind::CALENDAR_WEEKDAY.default_classes()}>{*weekday}</th>
                        }
                    </tr>
                </thead>
                <tbody>
                    {Lazy::new(|s| self.render_weeks(month, stop, s))}
                </tbody>
            </table>
        });
    }

    fn day_blocked(&self, date: CivilDate) -> bool {
        self.min.is_some_and(|min| date < min)
            || self.max.is_some_and(|max| date > max)
            || self.disabled.iter().any(|entry| entry == &date.iso())
    }

    fn render_weeks(&self, month: CivilMonth, stop: Option<CivilDate>, sink: &mut RenderSink<'_>) {
        let first = month.day(1).map(CivilDate::weekday).unwrap_or(0);
        let lead = (first + 7 - self.first_column) % 7;
        let mut slots: Vec<Option<u32>> = vec![None; lead as usize];
        slots.extend((1..=month.length()).map(Some));
        while !slots.len().is_multiple_of(7) {
            slots.push(None);
        }
        for week in slots.chunks(7) {
            sink.render(view! {
                <tr>
                    {Lazy::new(|s| {
                        for slot in week {
                            match slot {
                                Some(day) => self.render_cell(month, *day, stop, s),
                                None => render_blank(s),
                            }
                        }
                    })}
                </tr>
            });
        }
    }

    fn render_cell(
        &self,
        month: CivilMonth,
        day: u32,
        stop: Option<CivilDate>,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(date) = month.day(day) else {
            render_blank(sink);
            return;
        };
        let iso = date.iso();
        let selected = self.selected == Some(date);
        let blocked = self.day_blocked(date);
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
        let mut button = tabindex(AttrBag::new(), stop == Some(date))
            .attr("type", "button")
            .class(ElementKind::CALENDAR_DAY.default_classes())
            .data("kxed-day", &iso)
            .aria("selected", if selected { "true" } else { "false" });
        if date == civil::today() {
            button = button.data("today", "true");
        }
        if blocked {
            button = button.boolean("disabled", true);
        } else {
            button = button.data("kxed-date", &iso).data("livecell-label", label);
            // `$field.select` 由 store 直接消费、不交给组件；即时生效的日期字段（如表格面板筛选）要让组件收到这次改值，改走 `field:` 更新通道。
            button = if self.live && self.time.is_none() {
                button
                    .data("livecell-update", format!("field:{}", self.target))
                    .data("livecell-update-value", Value::String(iso).to_string())
            } else {
                button
                    .data("livecell-click", action)
                    .data("livecell-params", params.to_string())
            };
            if self.close_on_select {
                button = button.attr("x-on:click", "open = false");
            }
        }
        let day_text = day.to_string();
        sink.render(view! {
            <td class={ElementKind::CALENDAR_CELL.default_classes()}>
                <button ..button>{&day_text}</button>
            </td>
        });
    }
}

pub(super) fn render_blank(sink: &mut RenderSink<'_>) {
    sink.render(view! {
        <td class={ElementKind::CALENDAR_CELL.default_classes()}></td>
    });
}
