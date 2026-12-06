use super::{CheckboxGroup, CheckboxList, CheckboxOption};
use crate::sdui::fields::choice::{apply_grid, OptionText};
use crate::sdui::schema::{
    field::FieldChrome, prepared::PreparedField, ChoiceControlKind, ClosureCtx, ElementKind,
};
use crate::sdui::{Html, HtmlButton, HtmlDiv, HtmlInput, HtmlLabel, HtmlSpan, ToHtml};

impl CheckboxList {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, values) = self.field.bind_values(ctx, |ctx| {
            self.values.iter().map(|value| value.get(ctx)).collect()
        });
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let bulk = self.bulk_toggleable.get(&ctx);
        let select_all_label = self.select_all_label.get(&ctx);
        let deselect_all_label = self.deselect_all_label.get(&ctx);

        let mut groups = self.groups.clone();
        groups.extend(self.groups_resolver.get(&ctx));
        if !groups.is_empty() {
            let content = self.render_grouped(
                &prepared,
                &ctx,
                &values,
                &groups,
                searchable,
                bulk,
                &select_all_label,
                &deselect_all_label,
            );
            return prepared.wrap(content, FieldChrome::Group, None);
        }

        let mut all_options = self.options.clone();
        all_options.extend(self.options_resolver.get(&ctx));
        let content = self.render_flat(
            &prepared,
            &ctx,
            &values,
            &all_options,
            searchable,
            bulk,
            &select_all_label,
            &deselect_all_label,
        );
        prepared.wrap(content, FieldChrome::Group, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_flat(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        values: &[String],
        all_options: &[CheckboxOption],
        searchable: bool,
        bulk: bool,
        select_all_label: &str,
        deselect_all_label: &str,
    ) -> Html {
        let mut rendered = Vec::with_capacity(all_options.len());
        let mut option_values = Vec::with_capacity(all_options.len());
        for (index, option) in all_options.iter().enumerate() {
            let value = option.value.get(ctx);
            let label = option.label.get(ctx);
            let description = option.description_text(ctx);
            let disabled = option.disabled.get(ctx);
            if !disabled {
                option_values.push(value.clone());
            }
            rendered.push(render_option(
                prepared,
                &format!("{}-{index}", prepared.name),
                &value,
                &label,
                description.as_deref(),
                values.iter().any(|selected| selected == &value),
                disabled,
                searchable,
                None,
            ));
        }
        prepared.register_options(all_options.iter().map(|option| option.value.get(ctx)));

        let mut group = HtmlDiv::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if prepared.is_inline() {
            group = group.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        let leading_rows = usize::from(searchable) + usize::from(bulk && !option_values.is_empty());
        group = apply_grid(group, &self.grid, ctx, all_options.len(), leading_rows);
        if searchable {
            group = group
                .attr("x-data", "{search:''}")
                .child(self.search_input(prepared, ctx));
        }
        if bulk && !option_values.is_empty() {
            group = group.child(bulk_toggle_button(
                &prepared.name,
                &option_values,
                values,
                select_all_label,
                deselect_all_label,
            ));
        }
        group.children(rendered).to_html()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_grouped(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        values: &[String],
        groups: &[CheckboxGroup],
        searchable: bool,
        bulk: bool,
        select_all_label: &str,
        deselect_all_label: &str,
    ) -> Html {
        let mut registered = Vec::new();
        let mut group_nodes = Vec::with_capacity(groups.len());

        for (group_idx, group) in groups.iter().enumerate() {
            let heading = group.heading.get(ctx);
            let description = group.description.as_ref().map(|d| d.get(ctx));
            let mut item_nodes = Vec::with_capacity(group.options.len());
            let mut toggle_values = Vec::with_capacity(group.options.len());
            let mut search_haystack = vec![heading.clone()];

            for (opt_idx, option) in group.options.iter().enumerate() {
                let value = option.value.get(ctx);
                let label = option.label.get(ctx);
                let desc = option.description_text(ctx);
                let disabled = option.disabled.get(ctx);
                registered.push(value.clone());
                if !disabled {
                    toggle_values.push(value.clone());
                }
                search_haystack.push(label.clone());
                search_haystack.push(value.clone());
                if let Some(d) = &desc {
                    search_haystack.push(d.clone());
                }
                item_nodes.push(render_option(
                    prepared,
                    &format!("{}-g{group_idx}-{opt_idx}", prepared.name),
                    &value,
                    &label,
                    desc.as_deref(),
                    values.iter().any(|selected| selected == &value),
                    disabled,
                    searchable,
                    Some(&heading),
                ));
            }

            let mut header = HtmlDiv::new()
                .class("kxed-checkbox-group-header")
                .attr(
                    "style",
                    "display:flex;align-items:center;justify-content:space-between;gap:0.5rem;margin-bottom:0.5rem;",
                )
                .child(
                    HtmlDiv::new()
                        .child(
                            HtmlSpan::new()
                                .class("kxed-checkbox-group-heading")
                                .attr("style", "font-weight:600;")
                                .child(Html::text(&heading)),
                        )
                        .children(description.as_deref().map(|desc| {
                            HtmlSpan::new()
                                .class("kxed-checkbox-group-description")
                                .attr("style", "margin-left:0.5rem;opacity:0.75;font-size:0.875em;")
                                .child(Html::text(desc))
                                .to_html()
                        })),
                );
            if bulk && !toggle_values.is_empty() {
                header = header.child(bulk_toggle_button(
                    &prepared.name,
                    &toggle_values,
                    values,
                    select_all_label,
                    deselect_all_label,
                ));
            }

            let mut grid_box = HtmlDiv::new().class("kxed-checkbox-group-options");
            grid_box = apply_grid(grid_box, &self.grid, ctx, group.options.len(), 0);
            grid_box = grid_box.children(item_nodes);

            let mut card = HtmlDiv::new()
                .class("kxed-checkbox-group")
                .data("kxed-checkbox-group", &heading)
                .attr(
                    "style",
                    "border:1px solid var(--kxed-border, #e5e7eb);border-radius:0.5rem;padding:0.75rem;margin-bottom:0.75rem;",
                )
                .child(header)
                .child(grid_box);
            if searchable {
                let joined = search_haystack.join(" ");
                card = card.attr("x-show", show_expression(&joined));
            }
            group_nodes.push(card.to_html());
        }

        prepared.register_options(registered);
        let mut root = HtmlDiv::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if searchable {
            root = root
                .attr("x-data", "{search:''}")
                .child(self.search_input(prepared, ctx));
        }
        root.children(group_nodes).to_html()
    }

    fn search_input(&self, prepared: &PreparedField<'_>, ctx: &ClosureCtx<'_>) -> HtmlInput {
        HtmlInput::new()
            .class(ElementKind::OPTIONS_SEARCH.default_classes())
            .r#type("search")
            .placeholder(self.search_placeholder.get(ctx))
            .aria("label", prepared.search_label())
            .attr("x-model", "search")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_option(
    prepared: &PreparedField<'_>,
    id: &str,
    value: &str,
    label: &str,
    description: Option<&str>,
    checked: bool,
    disabled: bool,
    searchable: bool,
    group_heading: Option<&str>,
) -> Html {
    let mut input = HtmlInput::new()
        .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Checkbox))
        .data("livecell-value", "array")
        .id(id)
        .r#type("checkbox")
        .name(&prepared.name)
        .class(ElementKind::CHECKBOX.default_classes())
        .value(value);
    if checked {
        input = input.checked();
    }
    if disabled {
        input = input.disabled();
    }
    let text = OptionText::plain(label).describe(description);
    let mut item = HtmlLabel::new()
        .r#for(id)
        .data("livecell-key", format!("option:{}:{value}", prepared.name))
        .child(input)
        .child(text.render());
    if text.is_stacked() {
        item = item.class(ElementKind::OPTION_STACKED.default_classes());
    }
    if searchable {
        let hay = match (group_heading, description) {
            (Some(g), Some(d)) => format!("{g} {label} {value} {d}"),
            (Some(g), None) => format!("{g} {label} {value}"),
            (None, _) => label.to_owned(),
        };
        item = item.attr("x-show", show_expression(&hay));
    }
    item.to_html()
}

fn bulk_toggle_button(
    field_name: &str,
    group_values: &[String],
    selected: &[String],
    select_all_label: &str,
    deselect_all_label: &str,
) -> HtmlButton {
    let field_json = serde_json::to_string(field_name).expect("field name serializes");
    let group_json = serde_json::to_string(group_values).expect("group values serialize");
    let select_json = serde_json::to_string(select_all_label).expect("select label serializes");
    let deselect_json =
        serde_json::to_string(deselect_all_label).expect("deselect label serializes");
    let all_selected = !group_values.is_empty()
        && group_values
            .iter()
            .all(|item| selected.iter().any(|cur| cur == item));
    let initial_label = if all_selected {
        deselect_all_label
    } else {
        select_all_label
    };
    let on_click = format!(
        "(() => {{ const k = {field_json}; const g = {group_json}; const cur = Array.isArray($get(k)) ? [...$get(k)] : []; const all = g.length > 0 && g.every(v => cur.includes(v)); const next = all ? cur.filter(v => !g.includes(v)) : [...new Set([...cur, ...g])]; $set(k, next); }})()"
    );
    let label_expr = format!(
        "((() => {{ const g = {group_json}; const cur = Array.isArray($get({field_json})) ? $get({field_json}) : []; return g.length > 0 && g.every(v => cur.includes(v)); }})() ? {deselect_json} : {select_json})"
    );
    HtmlButton::new()
        .r#type("button")
        .class("kxed-checkbox-bulk-toggle")
        .data("kxed-bulk-toggle", field_name)
        .attr(
            "style",
            "font-size:0.8125rem;padding:0.125rem 0.5rem;border:1px solid var(--kxed-border, #d1d5db);border-radius:0.375rem;background:transparent;cursor:pointer;",
        )
        .attr("x-on:click", on_click)
        .attr("x-text", label_expr)
        .child(Html::text(initial_label))
}

/// 本地过滤：搜索词为空时全部显示，否则按标签做大小写无关的子串匹配。
fn show_expression(label: &str) -> String {
    let label = serde_json::to_string(label).expect("checkbox option label serializes");
    format!("search === '' || {label}.toLowerCase().includes(search.toLowerCase())")
}
