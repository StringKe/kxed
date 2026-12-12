use super::{CheckboxGroup, CheckboxList, CheckboxOption};
use crate::sdui::fields::choice::{apply_grid, OptionText};
use crate::sdui::schema::{
    field::FieldChrome, prepared::PreparedField, ChoiceControlKind, ClosureCtx, ElementKind,
};
use crate::sdui::{render_to_string, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink};

impl CheckboxList {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, values) = self.field.bind_values(ctx, |ctx| {
            self.values.iter().map(|value| value.get(ctx)).collect()
        });
        let (grouped_html, flat_result) = {
            let ctx = prepared.ctx();
            let searchable = self.searchable.get(&ctx);
            let bulk = self.bulk_toggleable.get(&ctx);
            let select_all_label = self.select_all_label.get(&ctx);
            let deselect_all_label = self.deselect_all_label.get(&ctx);

            let mut groups = self.groups.clone();
            groups.extend(self.groups_resolver.get(&ctx));
            if !groups.is_empty() {
                let html = render_to_string(|s| {
                    self.render_grouped(
                        &prepared,
                        &ctx,
                        &values,
                        &groups,
                        searchable,
                        bulk,
                        &select_all_label,
                        &deselect_all_label,
                        s,
                    );
                });
                (Some(html), None)
            } else {
                let mut all_options = self.options.clone();
                all_options.extend(self.options_resolver.get(&ctx));
                let pair = self.render_flat(
                    &prepared,
                    &ctx,
                    &values,
                    &all_options,
                    searchable,
                    bulk,
                    &select_all_label,
                    &deselect_all_label,
                );
                (None, Some(pair))
            }
        };
        if let Some(content) = grouped_html {
            prepared.wrap(PreEscaped(content), FieldChrome::Group, None, sink);
            return;
        }
        if let Some((content, header_action)) = flat_result {
            prepared.wrap_with_header_action(
                PreEscaped(content),
                FieldChrome::Group,
                None,
                header_action.map(PreEscaped),
                sink,
            );
        }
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
    ) -> (String, Option<String>) {
        let mut option_values = Vec::with_capacity(all_options.len());
        let mut resolved_options = Vec::with_capacity(all_options.len());
        for option in all_options {
            let value = option.value.get(ctx);
            let label = option.label.get(ctx);
            let description = option.description_text(ctx);
            let disabled = option.disabled.get(ctx);
            if !disabled {
                option_values.push(value.clone());
            }
            resolved_options.push((value, label, description, disabled));
        }
        prepared.register_options(resolved_options.iter().map(|(v, _, _, _)| v.clone()));

        let mut group_attrs = AttrBag::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if prepared.is_inline() {
            group_attrs = group_attrs.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        let leading_rows = usize::from(searchable);
        group_attrs = apply_grid(group_attrs, &self.grid, ctx, all_options.len(), leading_rows);
        if searchable {
            group_attrs = group_attrs.attr("x-data", "{search:''}");
        }
        let resolved_ref = resolved_options.as_slice();
        let content = render_to_string(|s| {
            s.render(view! {
                <div ..group_attrs>
                    @if searchable {
                        {Lazy::new(|s2: &mut RenderSink<'_>| self.render_search_input(prepared, ctx, s2))}
                    }
                    {Lazy::new(|s2: &mut RenderSink<'_>| {
                        for (index, (value, label, description, disabled)) in
                            resolved_ref.iter().enumerate()
                        {
                            render_option(
                                prepared,
                                &format!("{}-{index}", prepared.name),
                                value,
                                label,
                                description.as_deref(),
                                values.iter().any(|selected| selected == value),
                                *disabled,
                                searchable,
                                None,
                                s2,
                            );
                        }
                    })}
                </div>
            });
        });
        let header_action = (bulk && !option_values.is_empty()).then(|| {
            render_to_string(|s| {
                render_bulk_toggle_button(
                    &prepared.name,
                    &option_values,
                    values,
                    select_all_label,
                    deselect_all_label,
                    s,
                );
            })
        });
        (content, header_action)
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
        sink: &mut RenderSink<'_>,
    ) {
        let mut registered = Vec::new();
        for group in groups {
            for option in &group.options {
                registered.push(option.value.get(ctx));
            }
        }
        prepared.register_options(registered);

        let mut root_attrs = AttrBag::new()
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes());
        if searchable {
            root_attrs = root_attrs.attr("x-data", "{search:''}");
        }
        sink.render(view! {
            <div ..root_attrs>
                @if searchable {
                    {Lazy::new(|s: &mut RenderSink<'_>| self.render_search_input(prepared, ctx, s))}
                }
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    for (group_idx, group) in groups.iter().enumerate() {
                        let heading = group.heading.get(ctx);
                        let description = group.description.as_ref().map(|d| d.get(ctx));
                        let mut toggle_values = Vec::with_capacity(group.options.len());
                        let mut search_haystack = vec![heading.clone()];
                        let mut resolved_opts = Vec::with_capacity(group.options.len());

                        for option in &group.options {
                            let value = option.value.get(ctx);
                            let label = option.label.get(ctx);
                            let desc = option.description_text(ctx);
                            let disabled = option.disabled.get(ctx);
                            if !disabled {
                                toggle_values.push(value.clone());
                            }
                            search_haystack.push(label.clone());
                            search_haystack.push(value.clone());
                            if let Some(d) = &desc {
                                search_haystack.push(d.clone());
                            }
                            resolved_opts.push((value, label, desc, disabled));
                        }

                        let mut card_attrs = AttrBag::new()
                            .class("kxed-checkbox-group")
                            .data("kxed-checkbox-group", &heading)
                            .attr(
                                "style",
                                "border:1px solid var(--kxed-border, #e5e7eb);border-radius:0.5rem;padding:0.75rem;margin-bottom:0.75rem;",
                            );
                        if searchable {
                            let joined = search_haystack.join(" ");
                            card_attrs = card_attrs.attr("x-show", show_expression(&joined));
                        }

                        let grid_attrs = apply_grid(
                            AttrBag::new().class("kxed-checkbox-group-options"),
                            &self.grid,
                            ctx,
                            group.options.len(),
                            0,
                        );
                        let heading_ref = heading.as_str();
                        let desc_ref = description.as_deref();
                        let toggle_values_ref = toggle_values.as_slice();
                        let resolved_opts_ref = resolved_opts.as_slice();
                        let show_bulk = bulk && !toggle_values.is_empty();

                        s.render(view! {
                            <div ..card_attrs>
                                <div
                                    class="kxed-checkbox-group-header"
                                    style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem;margin-bottom:0.5rem;"
                                >
                                    <div>
                                        <span class="kxed-checkbox-group-heading" style="font-weight:600;">
                                            {heading_ref}
                                        </span>
                                        @match desc_ref {
                                            Some(desc) => {
                                                <span
                                                    class="kxed-checkbox-group-description"
                                                    style="margin-left:0.5rem;opacity:0.75;font-size:0.875em;"
                                                >
                                                    {desc}
                                                </span>
                                            },
                                            None => {},
                                        }
                                    </div>
                                    @if show_bulk {
                                        {Lazy::new(|s3: &mut RenderSink<'_>| {
                                            render_bulk_toggle_button(
                                                &prepared.name,
                                                toggle_values_ref,
                                                values,
                                                select_all_label,
                                                deselect_all_label,
                                                s3,
                                            );
                                        })}
                                    }
                                </div>
                                <div ..grid_attrs>
                                    {Lazy::new(|s3: &mut RenderSink<'_>| {
                                        for (opt_idx, (value, label, desc, disabled)) in
                                            resolved_opts_ref.iter().enumerate()
                                        {
                                            render_option(
                                                prepared,
                                                &format!("{}-g{group_idx}-{opt_idx}", prepared.name),
                                                value,
                                                label,
                                                desc.as_deref(),
                                                values.iter().any(|selected| selected == value),
                                                *disabled,
                                                searchable,
                                                Some(heading_ref),
                                                s3,
                                            );
                                        }
                                    })}
                                </div>
                            </div>
                        });
                    }
                })}
            </div>
        });
    }

    fn render_search_input(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let class = ElementKind::OPTIONS_SEARCH.default_classes();
        let placeholder = self.search_placeholder.get(ctx);
        let aria_label = prepared.search_label();
        sink.render(view! {
            <input
                class=class
                type="search"
                placeholder=placeholder.as_str()
                aria-label=aria_label.as_str()
                x-model="search"
            >
        });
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
    sink: &mut RenderSink<'_>,
) {
    let mut input_attrs = prepared
        .choice_control_attributes(ChoiceControlKind::Checkbox)
        .data("livecell-value", "array")
        .id(id)
        .attr("type", "checkbox")
        .name(&prepared.name)
        .class(ElementKind::CHECKBOX.default_classes())
        .attr("value", value);
    if checked {
        input_attrs = input_attrs.boolean("checked", true);
    }
    if disabled {
        input_attrs = input_attrs.boolean("disabled", true);
    }
    let text = OptionText::plain(label).describe(description);
    let mut item_attrs = AttrBag::new()
        .attr("for", id)
        .data("livecell-key", format!("option:{}:{value}", prepared.name));
    if text.is_stacked() {
        item_attrs = item_attrs.class(ElementKind::OPTION_STACKED.default_classes());
    }
    if searchable {
        let hay = match (group_heading, description) {
            (Some(g), Some(d)) => format!("{g} {label} {value} {d}"),
            (Some(g), None) => format!("{g} {label} {value}"),
            (None, _) => label.to_owned(),
        };
        item_attrs = item_attrs.attr("x-show", show_expression(&hay));
    }
    sink.render(view! {
        <label ..item_attrs>
            <input ..input_attrs>
            {Lazy::new(|s: &mut RenderSink<'_>| text.render(s))}
        </label>
    });
}

fn render_bulk_toggle_button(
    field_name: &str,
    group_values: &[String],
    selected: &[String],
    select_all_label: &str,
    deselect_all_label: &str,
    sink: &mut RenderSink<'_>,
) {
    let all_selected = !group_values.is_empty()
        && group_values
            .iter()
            .all(|item| selected.iter().any(|cur| cur == item));
    let initial_label = if all_selected {
        deselect_all_label
    } else {
        select_all_label
    };
    let options = serde_json::json!({
        "field": field_name,
        "values": group_values,
        "selectAllLabel": select_all_label,
        "deselectAllLabel": deselect_all_label,
    });
    let x_data = format!("kxedCheckboxBulk({options})");
    sink.render(view! {
        <button
            type="button"
            class="kxed-checkbox-bulk-toggle"
            data-kxed-bulk-toggle=field_name
            x-data=x_data.as_str()
            x-on:click="toggle()"
            x-text="label()"
        >
            {initial_label}
        </button>
    });
}

/// 本地过滤：搜索词为空时全部显示，否则按标签做大小写无关的子串匹配。
fn show_expression(label: &str) -> String {
    let label = serde_json::to_string(label).expect("checkbox option label serializes");
    format!("search === '' || {label}.toLowerCase().includes(search.toLowerCase())")
}
