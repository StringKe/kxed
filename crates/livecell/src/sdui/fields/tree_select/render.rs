use super::TreeSelect;
use crate::sdui::fields::autocomplete::listbox::{
    ROOT, TAG_LIST, render_combobox_chevron, tag_list_id,
};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size, field::FieldChrome};
use crate::sdui::tree::{
    MoveLabels, TreeIndex, TreeMarkup, TreeView, ValueBinding, ValueMode, render_tree,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, view};

impl TreeSelect {
    pub(super) fn mode(&self) -> ValueMode {
        if self.state.is_checkable() {
            ValueMode::Checked(self.strategy)
        } else if self.state.is_multiple() {
            ValueMode::Multiple
        } else {
            ValueMode::Single
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let binding = ValueBinding {
            path: prepared.name.clone(),
            mode: self.mode(),
        };
        let view = {
            let ctx = prepared.ctx();
            self.state.view(|path| ctx.get(path), Some(&binding))
        };
        let index = TreeIndex::new(self.state.nodes());
        let values = shown_values(&index, &view, binding.mode);
        let prepared = prepared.with_state(values.join(","));
        let (control_html, control_assets) = crate::sdui::render_with_assets(|s| {
            let ctx = prepared.ctx();
            let editable = self.field.is_interactive(&ctx);
            let panel_id = format!("{}-tree", prepared.name);
            let mut hidden = prepared
                .control_attributes()
                .attr("type", "hidden")
                .name(&prepared.name)
                .attr("value", values.join(","));
            if binding.mode != ValueMode::Single {
                hidden = hidden.data("livecell-value", "array");
            }
            let trigger_state = prepared.combobox_attributes(AttrBag::new());
            let shown = Shown {
                trigger_state: &trigger_state,
                name: &prepared.name,
                panel_id: &panel_id,
                index: &index,
                values: &values,
                mode: binding.mode,
                editable,
            };
            let root_attrs = AttrBag::new()
                .class(ROOT.default_classes())
                .class(ElementKind::TREE_SELECT.default_classes())
                .attr("x-data", "kxedPicker()")
                .attr("x-on:keydown.escape", "escape($event)")
                .attr("x-on:click.outside", "close()");
            let panel_data = editable.then(|| {
                let search_label = prepared.search_label();
                let placeholder = self.search_placeholder.get(&ctx);
                let searchable = self.searchable.get(&ctx);
                let search_text = view.search.clone();
                let markup = TreeMarkup {
                    state: &self.state,
                    view,
                    label: Some(self.field.attribute_name(&ctx)),
                    show_line: self.show_line.get(&ctx),
                    show_icon: true,
                    interactive: true,
                    close_on_select: binding.mode == ValueMode::Single,
                    empty_message: self.empty_message.get(&ctx),
                    no_match_message: self.no_match_message.get(&ctx),
                    move_labels: MoveLabels::new(&ctx),
                };
                (search_label, placeholder, searchable, search_text, markup)
            });
            let panel_id_ref = panel_id.as_str();
            let ctx_ref = &ctx;
            let shown_ref = &shown;
            s.render(view! {
                <div ..root_attrs>
                    <input ..hidden>
                    @if binding.mode != ValueMode::Single {
                        {Lazy::new(|s| self.render_tag_list(shown_ref, ctx_ref, s))}
                    }
                    {Lazy::new(|s| self.render_trigger(shown_ref, ctx_ref, s))}
                    {panel_data.as_ref().map(|(search_label, placeholder, searchable, search_text, markup)| {
                        Lazy::new(|s| {
                            self.render_panel(panel_id_ref, markup, *searchable, search_text, placeholder, search_label, ctx_ref, s);
                        })
                    })}
                </div>
            });
        });
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                crate::sdui::bundles::push_sdui_components(s);
                crate::sdui::bundles::push_form_widgets(s);
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            },
            sink,
        );
    }

    fn render_trigger(&self, shown: &Shown<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Shown {
            trigger_state,
            name,
            panel_id,
            index,
            values,
            mode,
            editable,
        } = *shown;
        let mut trigger = AttrBag::new()
            .id(name)
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::TREE_SELECT_TRIGGER.default_classes())
            .role("combobox")
            .data("livecell-invalid-for", ctx.item_path(name))
            .aria("label", self.field.attribute_name(ctx))
            .aria("haspopup", "tree")
            .aria("expanded", "false")
            .aria("controls", panel_id)
            .merge(trigger_state);
        if self.field.is_disabled(ctx) {
            trigger = trigger.aria("disabled", "true").tabindex(-1);
        } else if self.field.is_readonly(ctx) {
            trigger = trigger.aria("readonly", "true").tabindex(0);
        } else {
            trigger = trigger
                .tabindex(0)
                .attr("x-bind:aria-expanded", "open")
                .attr("x-on:click", "toggle()")
                .attr("x-on:keydown.enter.prevent", "toggle()")
                .attr("x-on:keydown.space.prevent", "toggle()")
                .attr("x-on:keydown.arrow-down.prevent", "show()");
        }
        if mode != ValueMode::Single && editable {
            trigger = trigger.data("livecell-tag-remove", tag_list_id(name));
        }
        let single_label = values
            .first()
            .filter(|_| mode == ValueMode::Single)
            .map(|value| index.label(value).unwrap_or(value));
        let placeholder = if single_label.is_none() {
            Some(
                self.field
                    .placeholder
                    .as_ref()
                    .map_or_else(|| ctx.sdui("sdui-select-placeholder"), |text| text.get(ctx)),
            )
        } else {
            None
        };
        sink.render(view! {
            <div ..trigger>
                {single_label}
                {placeholder.as_deref().map(|placeholder| view! {
                    <span class={ElementKind::TREE_SELECT_PLACEHOLDER.default_classes()}>{placeholder}</span>
                })}
                {Lazy::new(render_combobox_chevron)}
            </div>
        });
    }

    /// 多选的已选项与 Cascader、TagsInput 同取 `.kxed-tag` 标签和可聚焦的移除键，排在触发器之外。
    fn render_tag_list(&self, shown: &Shown<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let operation = match shown.mode {
            ValueMode::Checked(_) => "check",
            _ => "select",
        };
        let list_id = tag_list_id(shown.name);
        sink.render(view! {
            <div id={&list_id} class={TAG_LIST.default_classes()}>
                @for value in shown.values key=value.as_str() {
                    {Lazy::new(|s| {
                        let label = shown.index.label(value).unwrap_or(value);
                        let key = format!("tree-select-tag:{}:{value}", shown.name);
                        let can_remove = shown.editable
                            && shown.index.contains(value)
                            && !shown.index.is_disabled(value);
                        s.render(view! {
                            <span class={ElementKind::TAG.default_classes()} data-livecell-key={&key}>
                                {label}
                                @if can_remove {
                                    {Lazy::new(|s| {
                                        let params = serde_json::to_string(&[value.as_str()])
                                            .expect("tree select value serializes");
                                        // 照 Mantine Pill 不进 Tab 序：触发器上的 Backspace 移除末项（`data-livecell-tag-remove`）。
                                        let extra = AttrBag::new()
                                            .class(ElementKind::TAG_CLOSE.default_classes())
                                            .aria("hidden", "true")
                                            .tabindex(-1)
                                            .data("livecell-click", self.state.action(operation))
                                            .data("livecell-params", params);
                                        crate::sdui::close_button(
                                            ctx.sdui_with(
                                                "sdui-remove-item",
                                                &[("item", label.to_string().into())],
                                            ),
                                            Size::Md,
                                            crate::sdui::CloseVariant::Transparent,
                                            extra,
                                        )
                                        .render_to(s);
                                    })}
                                }
                            </span>
                        });
                    })}
                }
            </div>
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel(
        &self,
        panel_id: &str,
        markup: &TreeMarkup<'_>,
        searchable: bool,
        search_text: &str,
        placeholder: &str,
        search_label: &str,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let mut tree_attrs = AttrBag::new().class(ElementKind::TREE.default_classes());
        if markup.show_line {
            tree_attrs = tree_attrs.class(ElementKind::TREE_SHOW_LINE.default_classes());
        }
        let panel_attrs = AttrBag::new()
            .id(panel_id)
            .class(ElementKind::TREE_SELECT_PANEL.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "");
        sink.render(view! {
            <div ..panel_attrs>
                <div ..tree_attrs>
                    @if searchable {
                        {Lazy::new(|s| {
                            crate::sdui::tree::search_input(
                                &self.state,
                                search_text,
                                placeholder,
                                search_label,
                                ctx,
                                s,
                            );
                        })}
                    }
                    {Lazy::new(|s| render_tree(markup, s))}
                </div>
            </div>
        });
    }
}

/// 触发器一次渲染需要的已求值状态。
#[derive(Clone, Copy)]
struct Shown<'a> {
    trigger_state: &'a AttrBag,
    name: &'a str,
    panel_id: &'a str,
    index: &'a TreeIndex,
    values: &'a [String],
    mode: ValueMode,
    editable: bool,
}

/// 触发器与 hidden input 上的值：单选一个 id，多选按先序，勾选按回显策略折叠。
fn shown_values(index: &TreeIndex, view: &TreeView, mode: ValueMode) -> Vec<String> {
    match mode {
        ValueMode::Single => index
            .known(view.selected.iter().cloned())
            .into_iter()
            .take(1)
            .collect(),
        ValueMode::Multiple => index.known(view.selected.iter().cloned()),
        ValueMode::Checked(strategy) => {
            crate::sdui::tree::strategy_values(index, &view.check.checked, strategy)
        }
    }
}
