use super::DateRangeFilter;
use crate::sdui::fields::native::{
    DateRange, RangePart, calendar_popover_motion, initial_month, month_key, month_names,
    render_calendar_core, render_range_text, render_trigger, trigger_base,
};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::{PreparedFilter, TableFilter};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, push_style};

impl DateRangeFilter {
    pub(super) fn render_control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_form_widgets(sink);
        push_style(sink, crate::sdui::style!(file: "assets/datetime.css"));
        let ctx = filter.ctx();
        let start_key = self.start_key();
        let end_key = self.end_key();
        let from_val = filter.text(&start_key);
        let to_val = filter.text(&end_key);
        let range = DateRange::new(from_val.clone(), to_val.clone());
        let month = initial_month(&range);
        let month_json =
            serde_json::to_string(&month_names(ctx)).unwrap_or_else(|_| "[]".to_string());
        let panel_id = format!(
            "kxed-filter-date-{}-calendar",
            filter.field_name(&start_key).replace(['$', '.'], "-")
        );
        // 主行用标题当占位，两端都空时栏的样式只留起点这一段。
        let from_ph = filter
            .placeholder(
                self.label(ctx),
                Some(ctx.sdui("sdui-date-from-placeholder")),
            )
            .unwrap_or_default();
        let to_ph = ctx.sdui("sdui-date-to-placeholder");
        let sep_text = ctx.sdui("sdui-range-to");
        let clear_label = ctx.sdui("sdui-clear");
        let active = filter.is_active();
        // 清除键保持可聚焦：有键盘替代操作后照 Mantine 改成 tabindex -1 加 aria-hidden。
        let clear = active.then(|| {
            crate::sdui::close_button(
                format!("{clear_label} {}", self.label(ctx)),
                crate::sdui::Size::Sm,
                crate::sdui::CloseVariant::Transparent,
                AttrBag::new()
                    .class("kxed-date-range-clear")
                    .data("kxed-range-clear", ""),
            )
        });
        let has_presets = !self.presets.is_empty();

        let root_attrs = AttrBag::new()
            .class("kxed-date-picker kxed-range-picker kxed-filter-date-range")
            .data("livecell-date-range", "")
            .data("kxed-range-mode", "dual")
            .data("range-semantics", "half-open")
            .data("kxed-range-month", month_key(month))
            .data("kxed-range-months", month_json)
            .data("kxed-first-day", "1")
            .attr("x-data", "kxedPicker()")
            .attr("x-on:click.outside", "close()")
            .attr("x-on:keydown.escape", "escape($event)");

        let trigger_id = format!("{panel_id}-trigger");
        let text_id = format!("{panel_id}-text");
        let mut panel_attrs = calendar_popover_motion(AttrBag::new())
            .id(&panel_id)
            .role("dialog")
            .aria("label", self.label(ctx))
            .class("kxed-calendar kxed-range-calendar")
            .data("kxed-calendar-view", "day")
            .attr("x-show", "open")
            .attr("x-cloak", "");
        if has_presets {
            panel_attrs = panel_attrs.class("kxed-range-calendar-split");
        }

        let trigger_attrs = trigger_base(
            AttrBag::new()
                .class(ElementKind::INPUT.default_classes())
                .id(&trigger_id)
                .aria("label", self.label(ctx))
                .aria("labelledby", format!("{trigger_id} {text_id}")),
            &panel_id,
            true,
        );
        let from = RangePart {
            role: "start",
            value: &from_val,
            placeholder: &from_ph,
            disabled: false,
            readonly: false,
        };
        let to = RangePart {
            role: "end",
            value: &to_val,
            placeholder: &to_ph,
            disabled: false,
            readonly: false,
        };
        let trigger_view = Lazy::new(|s: &mut RenderSink<'_>| {
            render_trigger(
                &trigger_attrs,
                |s| render_range_text(&text_id, &from, &sep_text, &to, s),
                s,
            );
        });
        let from_view = Lazy::new(|s: &mut RenderSink<'_>| {
            from.render_state(self.part_wire(filter, &start_key), s);
        });
        let to_view = Lazy::new(|s: &mut RenderSink<'_>| {
            to.render_state(self.part_wire(filter, &end_key), s);
        });
        let presets_view = Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_presets_sidebar(filter, s);
        });
        let calendar_view = Lazy::new(|s: &mut RenderSink<'_>| {
            render_calendar_core(ctx, month, &range, None, None, true, s);
        });

        sink.render(crate::view! {
            <div ..&root_attrs>
                <div class={ElementKind::INPUT_WRAP.default_classes()}>
                    {&trigger_view}
                    {&clear}
                    {&from_view}
                    {&to_view}
                </div>
                <div ..&panel_attrs>
                    @if has_presets {
                        {&presets_view}
                    }
                    <div class="kxed-range-calendar-main">{&calendar_view}</div>
                </div>
            </div>
        });
    }

    /// 两端各绑一个筛选 key。面板排布没有提交按钮，选定日期就要回传；草稿排布由「查询」统一提交。
    fn part_wire(&self, filter: &PreparedFilter<'_>, key: &str) -> AttrBag {
        if filter.is_drafting() {
            AttrBag::new().data("livecell-bind", filter.target(key))
        } else {
            AttrBag::new()
                .data("livecell-model", filter.target(key))
                .data("livecell-events", "change")
        }
    }

    fn write_presets_sidebar(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        if self.presets.is_empty() {
            return;
        }
        let (y, m, d) = self.today();
        let ctx = filter.ctx();
        let start_key = self.start_key();
        let end_key = self.end_key();
        let cur_from = filter.text(&start_key);
        let cur_to = filter.text(&end_key);
        let bar_attrs = AttrBag::new()
            .class("kxed-range-presets-sidebar")
            .data("kxed-range-presets", "")
            .role("group")
            .aria("label", self.label(ctx));
        let items: Vec<(AttrBag, String)> = self
            .presets
            .iter()
            .map(|preset| {
                let (from, until) = preset.resolve_on(y, m, d);
                let active = cur_from == from && cur_to == until;
                let btn_attrs = AttrBag::new()
                    .attr("type", "button")
                    .class("kxed-range-preset-item")
                    .data("kxed-range-preset", preset.key())
                    .data("start", &from)
                    .data("end", &until)
                    .aria("pressed", if active { "true" } else { "false" })
                    .attr("x-on:click", "close()");
                (btn_attrs, ctx.sdui(preset.i18n_key()))
            })
            .collect();
        sink.render(crate::view! {
            <div ..&bar_attrs>
                @for (idx, (btn_attrs, label)) in items.iter().enumerate() key=idx {
                    <button ..btn_attrs>{label}</button>
                }
            </div>
        });
    }
}
