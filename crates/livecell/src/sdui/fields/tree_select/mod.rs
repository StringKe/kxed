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
use crate::sdui::{Html, HtmlDiv, HtmlInput, HtmlSpan, ToHtml};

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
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
        let ctx = prepared.ctx();
        let editable = self.field.is_interactive(&ctx);
        let panel_id = format!("{}-tree", prepared.name);
        let mut hidden = prepared.control_attributes();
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
        let mut root = HtmlDiv::new()
            .class(ROOT.default_classes())
            .class(ElementKind::TREE_SELECT.default_classes())
            .attr("x-data", "kxedPicker()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "open=false")
            .child(
                HtmlInput::new()
                    .with_attributes(hidden)
                    .r#type("hidden")
                    .name(&prepared.name)
                    .value(values.join(",")),
            );
        if binding.mode != ValueMode::Single {
            root = root.child(self.tag_list(&shown, &ctx));
        }
        root = root.child(self.trigger(&shown, &ctx));
        if editable {
            let search_label = prepared.search_label();
            root = root.child(self.panel(&panel_id, view, binding.mode, &search_label, &ctx));
        }
        prepared.wrap(root.to_html(), FieldChrome::Group, None)
    }

    fn trigger(&self, shown: &Shown<'_>, ctx: &ClosureCtx<'_>) -> Html {
        let Shown {
            name,
            panel_id,
            index,
            values,
            mode,
            editable,
        } = *shown;
        let mut trigger = HtmlDiv::new()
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
        if let Some(value) = values.first().filter(|_| mode == ValueMode::Single) {
            return trigger
                .child(Html::text(index.label(value).unwrap_or(value)))
                .to_html();
        }
        let placeholder = self
            .field
            .placeholder
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-select-placeholder"), |text| text.get(ctx));
        trigger
            .child(
                HtmlSpan::new()
                    .class(ElementKind::TREE_SELECT_PLACEHOLDER.default_classes())
                    .child(Html::text(&placeholder)),
            )
            .to_html()
    }

    /// 多选的已选项与 Cascader、TagsInput 同取 `.kxed-tag` 标签和可聚焦的移除键，排在触发器之外。
    fn tag_list(&self, shown: &Shown<'_>, ctx: &ClosureCtx<'_>) -> Html {
        let operation = match shown.mode {
            ValueMode::Checked(_) => "check",
            _ => "select",
        };
        let items = shown.values.iter().map(|value| {
            let label = shown.index.label(value).unwrap_or(value);
            let mut tag = HtmlSpan::new()
                .class(ElementKind::TAG.default_classes())
                .data(
                    "livecell-key",
                    format!("tree-select-tag:{}:{value}", shown.name),
                )
                .child(Html::text(label));
            if shown.editable && shown.index.contains(value) && !shown.index.is_disabled(value) {
                let params =
                    serde_json::to_string(&[value.as_str()]).expect("tree select value serializes");
                tag = tag.child(
                    remove_key(
                        ctx.sdui_with("sdui-remove-item", &[("item", label.to_string().into())]),
                    )
                    .data("livecell-click", self.state.action(operation))
                    .data("livecell-params", params),
                );
            }
            tag.to_html()
        });
        HtmlDiv::new()
            .id(tag_list_id(shown.name))
            .class(TAG_LIST.default_classes())
            .children(items)
            .to_html()
    }

    fn panel(
        &self,
        panel_id: &str,
        view: TreeView,
        mode: ValueMode,
        search_label: &str,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        let placeholder = self.search_placeholder.get(ctx);
        let searchable = self.searchable.get(ctx);
        let search = searchable.then(|| {
            crate::sdui::tree::search_input(
                &self.state,
                &view.search,
                &placeholder,
                search_label,
                ctx,
            )
        });
        let markup = TreeMarkup {
            state: &self.state,
            view,
            label: Some(self.field.attribute_name(ctx)),
            show_line: self.show_line.get(ctx),
            show_icon: true,
            interactive: true,
            close_on_select: mode == ValueMode::Single,
            empty_message: self.empty_message.get(ctx),
            no_match_message: self.no_match_message.get(ctx),
        };
        let mut tree = HtmlDiv::new().class(ElementKind::TREE.default_classes());
        if markup.show_line {
            tree = tree.class(ElementKind::TREE_SHOW_LINE.default_classes());
        }
        if let Some(search) = search {
            tree = tree.child(search);
        }
        slide_motion(HtmlDiv::new())
            .id(panel_id)
            .class(ElementKind::TREE_SELECT_PANEL.default_classes())
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .child(tree.child(render_tree(&markup)))
            .to_html()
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
