//! TreeSelect 字段：已选值显示在触发器里，下拉面板里是一棵 `Tree`。
//! 选择、勾选、展开与搜索都是 `TreeState` 的服务端动作，字段值只由服务端按树里存在的 id 写回，浏览器不拼整组新值。

#[cfg(test)]
mod tests;
mod value;

use crate::sdui::fields::autocomplete::listbox::{
    picker_style, remove_key, slide_motion, tag_list_id, ROOT, TAG_LIST,
};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::tree::{
    render_tree, tree_style, ShowChecked, TreeIndex, TreeMarkup, TreeState, TreeView, ValueBinding,
    ValueMode,
};
use crate::sdui::{view, AttrBag, AttrBagExt, Lazy, RenderSink};

pub struct TreeSelect {
    pub(super) field: Field,
    state: TreeState,
    strategy: ShowChecked,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
    show_line: Closure<bool>,
    empty_message: Closure<String>,
    no_match_message: Closure<String>,
}

impl TreeSelect {
    /// 单选、多选还是勾选多选由 `TreeState` 的 `multiple` 与 `checkable` 决定；字段值缺席时取状态里的默认选择。
    /// 构造时登记一条 `tree_select` 规则，只接受当前树里存在的 id。
    pub fn make(name: impl IntoClosure<String>, state: &TreeState) -> Self {
        let mut field = Field::new(name, ElementKind::TREE_SELECT);
        field.assets = std::mem::take(&mut field.assets).styles([picker_style(), tree_style()]);
        field.rules.push(value::known_ids_rule(state));
        Self {
            field,
            state: state.clone(),
            strategy: ShowChecked::default(),
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            show_line: Closure::value(false),
            empty_message: crate::sdui::i18n::msg("sdui-no-items"),
            no_match_message: crate::sdui::i18n::msg("sdui-no-matching-items"),
        }
    }

    /// 勾选多选时值里放哪些节点，只影响勾选模式。
    pub fn show_checked_strategy(mut self, strategy: ShowChecked) -> Self {
        self.strategy = strategy;
        self
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    pub fn with_lines(self) -> Self {
        self.with_lines_if(true)
    }

    pub fn with_lines_if(mut self, show: impl IntoClosure<bool>) -> Self {
        self.show_line = show.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    pub fn no_match_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.no_match_message = message.into_closure();
        self
    }

    fn mode(&self) -> ValueMode {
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
            let shown = Shown {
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
                .attr("x-on:click.outside", "open=false");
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
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }

    fn render_trigger(&self, shown: &Shown<'_>, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Shown {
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
            .data("livecell-invalid-for", name)
            .aria("label", self.field.attribute_name(ctx))
            .aria("haspopup", "tree")
            .aria("expanded", "false")
            .aria("controls", panel_id);
        if ctx.validation_error(name).is_some() || self.field.error.is_some() {
            trigger = trigger
                .aria("invalid", "true")
                .aria("describedby", format!("{name}-error"));
        }
        if self.field.is_disabled(ctx) {
            trigger = trigger.aria("disabled", "true").tabindex(-1);
        } else if self.field.readonly.get(ctx) {
            trigger = trigger.aria("readonly", "true").tabindex(0);
        } else {
            trigger = trigger
                .tabindex(0)
                .attr("x-bind:aria-expanded", "open")
                .attr("x-on:click", "open = !open")
                .attr("x-on:keydown.enter.prevent", "open = !open")
                .attr("x-on:keydown.space.prevent", "open = !open")
                .attr("x-on:keydown.arrow-down.prevent", "open = true");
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
                                        let extra = AttrBag::new()
                                            .data("livecell-click", self.state.action(operation))
                                            .data("livecell-params", params);
                                        remove_key(
                                            ctx.sdui_with(
                                                "sdui-remove-item",
                                                &[("item", label.to_string().into())],
                                            ),
                                            extra,
                                            s,
                                        );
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
        let panel_attrs = slide_motion(AttrBag::new())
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

field_builders!(TreeSelect);
