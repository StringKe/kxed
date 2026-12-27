//! `SelectFilter` 的可搜索与多选下拉渲染。

use super::SelectFilter;
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::fields::{Select, SelectOption};
use crate::sdui::schema::{ElementKind, LiveBinding, Schema};
use crate::sdui::table::filter::{PreparedFilter, TableFilter, contains_option};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, push_style};

const CHECKLIST_OPTION: ElementKind = ElementKind::new("kxed-select-check");
/// 值是要写入的字段路径。
const COMMIT_ON_CLOSE: &str = "data-kxed-commit-on-close";

impl SelectFilter {
    /// 没选值时的文字：默认「全部」，顶部筛选栏主行换成标题。
    fn idle_text(&self, filter: &PreparedFilter<'_>) -> String {
        let ctx = filter.ctx();
        let own = Some(self.placeholder.get(ctx));
        filter
            .placeholder(TableFilter::label(self, ctx), own)
            .unwrap_or_default()
    }

    pub(super) fn render_control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        if self.searchable {
            self.render_searchable(filter, sink);
            return;
        }
        if self.multiple {
            self.checklist(filter, sink);
            return;
        }
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let resolved = self.resolved_options(filter);
        let selected = resolved
            .iter()
            .find(|(option_value, _)| contains_option(value, option_value))
            .map_or("", |(option_value, _)| option_value.as_str());
        let allow_empty = !self.hide_empty.get(ctx);
        let mut options = Vec::with_capacity(resolved.len() + usize::from(allow_empty));
        if allow_empty {
            options.push(SimpleOption::new("", self.idle_text(filter)));
        }
        for (option_value, label) in &resolved {
            options.push(SimpleOption::new(option_value, label.clone()));
        }
        SimpleSelect::new(TableFilter::label(self, ctx), selected)
            .model(filter.target(&self.key))
            .options(options)
            .render(sink);
    }

    fn render_searchable(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let resolved = self.resolved_options(filter);
        let mut select = Select::make(filter.field_name(&self.key))
            .label(TableFilter::label(self, ctx))
            .hidden_label()
            .searchable()
            .placeholder(self.idle_text(filter))
            .options(resolved.iter().map(|(option_value, label)| {
                SelectOption::new(option_value.clone(), label.clone())
            }));
        if self.multiple {
            let selected_values: Vec<String> = resolved
                .iter()
                .filter(|(option_value, _)| contains_option(value, option_value))
                .map(|(option_value, _)| option_value.clone())
                .collect();
            select = select.multiple();
            if !selected_values.is_empty() {
                select = select.values(selected_values);
            }
        } else if let Some((selected, _)) = resolved
            .iter()
            .find(|(option_value, _)| contains_option(value, option_value))
        {
            select = select.value(selected.clone());
        }
        if !self.multiple {
            // 可搜索单选的选项里没有空项，清除键是回到「全部」的唯一入口。
            select = if self.hide_empty.get(ctx) {
                select.required()
            } else {
                select.clearable()
            };
        }
        if !filter.is_drafting() {
            select = if self.multiple {
                // 不挂 live：勾选只改浏览器，下拉收起时整组一次提交（见 `browser/components/picker.ts`）。
                select.extra_input_attribute(COMMIT_ON_CLOSE, filter.target(&self.key))
            } else {
                select.live_with(LiveBinding::new().on_change())
            };
        }
        Schema::new().component(select).render(ctx, sink);
    }

    /// 多选收成与单选同高的触发器，点开是一列勾选框。
    /// 原生 `<select multiple>` 渲染成多行列表框，会把同一行的筛选控件撑成不同高度。
    fn checklist(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        crate::sdui::bundles::push_form_widgets(sink);
        push_style(sink, crate::sdui::style!(file: "assets/pickers.css"));
        push_style(
            sink,
            crate::sdui::style!(file: "assets/select-dropdown.css"),
        );
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let label = TableFilter::label(self, ctx);
        let target = filter.target(&self.key);
        let drafting = filter.is_drafting();
        let resolved = self.resolved_options(filter);
        let summary = self.summary(filter);
        let mut summary_attrs = AttrBag::new().class("kxed-select-trigger-text");
        if summary.is_none() {
            summary_attrs =
                summary_attrs.class(ElementKind::TREE_SELECT_PLACEHOLDER.default_classes());
        }
        let summary = summary.unwrap_or_else(|| self.idle_text(filter));

        let root_attrs = AttrBag::new()
            .class("kxed-picker-root")
            .data("livecell-field", "")
            .attr("x-data", "kxedPicker()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "open=false");
        let list_id = format!("{}-listbox", filter.field_name(&self.key));
        let trigger_attrs = AttrBag::new()
            .class(ElementKind::INPUT.default_classes())
            .class("kxed-select-trigger")
            .role("combobox")
            .tabindex(0)
            .aria("label", &label)
            .aria("haspopup", "listbox")
            .aria("expanded", "false")
            .aria("controls", &list_id)
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open = !open")
            .attr("x-on:keydown.enter.prevent", "open = !open")
            .attr("x-on:keydown.space.prevent", "open = !open")
            .attr("x-on:keydown.arrow-down.prevent", "open = true");
        let dropdown_attrs = crate::sdui::overlay::DROPDOWN_TRANSITION
            .into_iter()
            .fold(AttrBag::new(), |panel, (name, value)| {
                panel.attr(name, value)
            })
            .attr("id", &list_id)
            .class("kxed-select-dropdown")
            .role("listbox")
            .aria("multiselectable", "true")
            .aria("label", &label)
            .attr("x-show", "open")
            .attr("x-cloak", "");

        let label_class = CHECKLIST_OPTION.default_classes();
        let items: Vec<(AttrBag, String)> = resolved
            .into_iter()
            .map(|(option_value, option_label)| {
                let mut input_attrs = AttrBag::new()
                    .class(ElementKind::CHECKBOX.default_classes())
                    .attr("type", "checkbox")
                    .role("option")
                    .attr("value", &option_value);
                if contains_option(value, &option_value) {
                    input_attrs = input_attrs.bool_attr("checked", true);
                }
                if drafting {
                    input_attrs = input_attrs
                        .data("livecell-debounce", "0")
                        .data("livecell-events", "change")
                        .data("livecell-model", &target)
                        .data("livecell-value", "array");
                }
                (input_attrs, option_label)
            })
            .collect();
        let mut checklist_attrs = AttrBag::new().class("kxed-select-checklist");
        if !drafting {
            checklist_attrs = checklist_attrs.attr(COMMIT_ON_CLOSE, &target);
        }

        sink.render(crate::view! {
            <div ..&root_attrs>
                <div ..&trigger_attrs>
                    <span ..&summary_attrs>{&summary}</span>
                    {crate::sdui::Lazy::new(crate::sdui::fields::render_combobox_chevron)}
                </div>
                <div ..&dropdown_attrs>
                    // 限高放在内层：浮层定位会把浮层自身的 max-height 写成可用视口高，盖掉样式表。
                    <div ..&checklist_attrs>
                        @for (idx, (input_attrs, option_label)) in items.iter().enumerate() key=idx {
                            <label class={label_class}>
                                <input ..input_attrs>
                                {option_label}
                            </label>
                        }
                    </div>
                </div>
            </div>
        });
    }
}
