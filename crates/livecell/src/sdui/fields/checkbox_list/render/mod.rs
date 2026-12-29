mod controls;

use super::{CheckboxGroup, CheckboxList, CheckboxOption};
use crate::sdui::fields::choice::{apply_grid, required_group};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, field::FieldChrome, prepared::PreparedField, shape::Leaf,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, view};
use controls::{render_bulk_toggle_button, render_option, searchable_item};

/// 可搜索时选项容器的作用域，脚本随搜索框登记。
const FILTER_SCOPE: &str = "kxedOptionFilter()";

impl CheckboxList {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, values) = self.field.bind_values(ctx, |ctx| {
            self.values.iter().map(|value| value.get(ctx)).collect()
        });
        let prepared = prepared.shaped(Leaf::Area);
        let ctx = prepared.ctx();
        let searchable = self.searchable.get(&ctx);
        let bulk = self.bulk_toggleable.get(&ctx) && prepared.field().is_interactive(&ctx);
        let select_all_label = self.select_all_label.get(&ctx);
        let deselect_all_label = self.deselect_all_label.get(&ctx);

        let mut groups = self.groups.clone();
        groups.extend(self.groups_resolver.get(&ctx));
        if !groups.is_empty() {
            prepared.wrap_control(
                FieldChrome::Group,
                |s| {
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
                },
                sink,
            );
        } else {
            let mut all_options = self.options.clone();
            all_options.extend(self.options_resolver.get(&ctx));
            self.render_flat(
                &prepared,
                &ctx,
                &values,
                &all_options,
                searchable,
                bulk,
                &select_all_label,
                &deselect_all_label,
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
        sink: &mut RenderSink<'_>,
    ) {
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

        let mut group_attrs = prepared
            .labelled(AttrBag::new())
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes())
            .role("group");
        if prepared.is_inline() {
            group_attrs = group_attrs.class(ElementKind::OPTIONS_INLINE.default_classes());
        }
        let leading_rows = usize::from(searchable);
        group_attrs = apply_grid(
            group_attrs,
            &self.grid,
            ctx,
            all_options.len(),
            leading_rows,
        );
        if searchable {
            group_attrs = group_attrs.attr("x-data", FILTER_SCOPE);
        }
        let (group_attrs, required_note) = required_group(prepared, group_attrs, true);
        let resolved_ref = resolved_options.as_slice();
        let content = view! {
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
            {PreEscaped(required_note.as_str())}
        };
        let header_action = (bulk && !option_values.is_empty()).then(|| {
            Lazy::new(|s| {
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
        prepared.wrap_with_header_action(content, FieldChrome::Group, None, header_action, sink);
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

        let mut root_attrs = prepared
            .labelled(AttrBag::new())
            .id(format!("{}-options", prepared.name))
            .class(ElementKind::CHECKBOX_LIST.default_classes())
            .role("group");
        if searchable {
            root_attrs = root_attrs.attr("x-data", FILTER_SCOPE);
        }
        let (root_attrs, required_note) = required_group(prepared, root_attrs, true);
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
                            .data("kxed-checkbox-group", &heading);
                        if searchable {
                            card_attrs = searchable_item(card_attrs, search_haystack.join(" "));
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
                                <div class="kxed-checkbox-group-header">
                                    <div>
                                        <span class="kxed-checkbox-group-heading">
                                            {heading_ref}
                                        </span>
                                        @match desc_ref {
                                            Some(desc) => {
                                                <span class="kxed-checkbox-group-description">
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
            {PreEscaped(required_note.as_str())}
        });
    }

    fn render_search_input(
        &self,
        prepared: &PreparedField<'_>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        crate::sdui::bundles::push_sdui_components(sink);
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
