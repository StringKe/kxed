use super::DateRangeFilter;
use crate::sdui::fields::native::{
    calendar_slide_motion, initial_month, month_key, month_names, render_calendar_core, DateRange,
};
use crate::sdui::icons;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::filter::{PreparedFilter, TableFilter};
use crate::sdui::{push_style, AttrBag, AttrBagExt, Lazy, RenderSink};

const ISO_DATE_PATTERN: &str = r"\d{4}-\d{2}-\d{2}";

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
        let range = DateRange::new(from_val, to_val);
        let month = initial_month(&range);
        let month_json =
            serde_json::to_string(&month_names(ctx)).unwrap_or_else(|_| "[]".to_string());
        let panel_id = format!(
            "kxed-filter-date-{}-calendar",
            filter.field_name(&start_key).replace(['$', '.'], "-")
        );
        let from_label = self.from_label.get(ctx);
        let to_label = self.to_label.get(ctx);
        let from_ph = ctx.sdui("sdui-date-from-placeholder");
        let to_ph = ctx.sdui("sdui-date-to-placeholder");
        let sep_text = ctx.sdui("sdui-range-to");
        let open_label = ctx.sdui("sdui-calendar-open");
        let clear_label = ctx.sdui("sdui-clear");
        let clear_aria = format!("{clear_label} {}", self.label(ctx));
        let active = filter.is_active();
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
            .attr("x-on:click.outside", "open = false")
            .attr("x-on:keydown.escape", "escape($event)");

        let mut panel_attrs = calendar_slide_motion(AttrBag::new())
            .id(&panel_id)
            .class("kxed-calendar kxed-range-calendar")
            .data("kxed-calendar-view", "day")
            .attr("x-show", "open")
            .attr("x-cloak", "");
        if has_presets {
            panel_attrs = panel_attrs.class("kxed-range-calendar-split");
        }

        let trigger_attrs = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::DATE_TRIGGER.default_classes())
            .attr("x-on:click", "open = !open")
            .attr("x-bind:aria-expanded", "open")
            .aria("controls", &panel_id)
            .aria("label", &open_label);

        let from_view = Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_part_input(filter, &start_key, "start", &from_label, &from_ph, s);
        });
        let to_view = Lazy::new(|s: &mut RenderSink<'_>| {
            self.write_part_input(filter, &end_key, "end", &to_label, &to_ph, s);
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
                    <div class="kxed-date-range">
                        {&from_view}
                        <span class="kxed-date-range-separator" aria-hidden="true">{&sep_text}</span>
                        {&to_view}
                        @if active {
                            <button
                                type="button"
                                class="kxed-date-range-clear"
                                data-kxed-range-clear=""
                                aria-label={&clear_aria}
                            >
                                {crate::sdui::close_icon()}
                            </button>
                        }
                    </div>
                    <button ..&trigger_attrs>{icons::calendar()}</button>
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

    fn write_part_input(
        &self,
        filter: &PreparedFilter<'_>,
        key: &str,
        role: &str,
        label: &str,
        placeholder: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .class(ElementKind::INPUT.default_classes())
            .attr("type", "text")
            .attr("autocomplete", "off")
            .attr("pattern", ISO_DATE_PATTERN)
            .attr("value", filter.text(key))
            .attr("placeholder", placeholder)
            .aria("label", label)
            .data("kxed-range-part", role)
            .data("livecell-model", filter.target(key))
            .attr("x-on:focus", "open = true")
            .attr("x-on:click", "open = true");
        // 面板排布没有提交按钮：选定或改写日期就要回传；草稿排布由「查询」统一提交。
        if !filter.is_drafting() {
            attrs = attrs.data("livecell-events", "change");
        }
        sink.render(crate::view! { <input ..attrs> });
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
                    .attr("x-on:click", "open = false");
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
