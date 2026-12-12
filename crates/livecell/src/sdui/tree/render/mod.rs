//! `Tree` 组件与共用的树渲染。render 只读 `TreeState` 与 store 的合并视图，不取数；只输出已展开节点的子树，大数据量时 DOM 规模跟着展开范围走。

mod item;

use super::index::TreeIndex;
use super::search::TreeFilter;
use super::state::{TreeView, KEY_SEARCH};
use super::{tree_style, TreeState};
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent};
use crate::sdui::{push_style, ElementKind, RenderSink, RenderSsr, RenderSsrExt};

/// 已求值的树渲染配置，`Tree` 与 `TreeSelect` 共用。
pub(crate) struct TreeMarkup<'a> {
    pub state: &'a TreeState,
    pub view: TreeView,
    pub label: Option<String>,
    pub show_line: bool,
    pub show_icon: bool,
    /// 关掉时不输出任何动作，只读展示；disabled 或 readonly 的 TreeSelect 用它。
    pub interactive: bool,
    /// 单选 TreeSelect 选中后收起面板，只改 Alpine 本地的开合状态。
    pub close_on_select: bool,
    pub empty_message: String,
    pub no_match_message: String,
}

/// 通用树组件。数据与交互状态在 `TreeState`，这里只放展示选项。
pub struct Tree {
    state: TreeState,
    label: Option<Closure<String>>,
    show_line: Closure<bool>,
    show_icon: Closure<bool>,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
    empty_message: Closure<String>,
    no_match_message: Closure<String>,
}

impl Tree {
    /// `SchemaComponent` 要求 'static，这里克隆一份状态。
    pub fn make(state: &TreeState) -> Self {
        Self {
            state: state.clone(),
            label: None,
            show_line: Closure::value(false),
            show_icon: Closure::value(true),
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            empty_message: crate::sdui::i18n::msg("sdui-no-items"),
            no_match_message: crate::sdui::i18n::msg("sdui-no-matching-items"),
        }
    }

    /// 树的可访问名称，写到 `role="tree"` 的 `aria-label` 上。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn with_lines(self) -> Self {
        self.with_lines_if(true)
    }

    pub fn with_lines_if(mut self, show: impl IntoClosure<bool>) -> Self {
        self.show_line = show.into_closure();
        self
    }

    /// 不画节点图标，默认画；与 `Alert::without_icon` 同名同义。
    pub fn without_icon(self) -> Self {
        self.without_icon_if(true)
    }

    pub fn without_icon_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.show_icon = Closure::new(move |ctx| !off.get(ctx));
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

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty_message = message.into_closure();
        self
    }

    pub fn no_match_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.no_match_message = message.into_closure();
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for Tree {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Tree {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let view = self.state.view(|path| ctx.get(path), None);
        let markup = TreeMarkup {
            state: &self.state,
            view,
            label: self.label.as_ref().map(|label| label.get(ctx)),
            show_line: self.show_line.get(ctx),
            show_icon: self.show_icon.get(ctx),
            interactive: true,
            close_on_select: false,
            empty_message: self.empty_message.get(ctx),
            no_match_message: self.no_match_message.get(ctx),
        };
        sink.buf.push_static("<div class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TREE.default_classes());
        if markup.show_line {
            sink.buf.push_static(" ");
            sink.buf
                .push_attr_escaped(ElementKind::TREE_SHOW_LINE.default_classes());
        }
        sink.buf.push_static("\" data-livecell-key=\"tree:");
        sink.buf.push_attr_escaped(&self.state.field_root());
        sink.buf.push_static("\">");
        if self.searchable.get(ctx) {
            let placeholder = self.search_placeholder.get(ctx);
            search_input(
                &self.state,
                &markup.view.search,
                &placeholder,
                &placeholder,
                ctx,
                sink,
            );
        }
        render_tree(&markup, sink);
        sink.buf.push_static("</div>");
        push_style(sink, tree_style());
    }
}

/// 搜索框写 `field:$tree.<名>.search`，过滤在服务端按已取回的节点做。
pub(crate) fn search_input(
    state: &TreeState,
    value: &str,
    placeholder: &str,
    label: &str,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let target = state.field_target(KEY_SEARCH);
    sink.buf.push_static("<input class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::INPUT.default_classes());
    sink.buf.push_static(" ");
    sink.buf
        .push_attr_escaped(ElementKind::TREE_SEARCH.default_classes());
    sink.buf.push_static("\" type=\"search\" value=\"");
    sink.buf.push_attr_escaped(value);
    sink.buf.push_static("\" placeholder=\"");
    sink.buf.push_attr_escaped(placeholder);
    sink.buf.push_static("\" aria-label=\"");
    sink.buf.push_attr_escaped(label);
    sink.buf.push_static("\" data-livecell-model=\"");
    sink.buf.push_attr_escaped(&target);
    sink.buf
        .push_static("\" data-livecell-events=\"input\" data-livecell-debounce=\"200\"");
    if ctx.is_recovery_enabled() {
        sink.buf.push_static(" data-livecell-restore=\"");
        sink.buf.push_attr_escaped(&target);
        sink.buf.push_static("\"");
    }
    sink.buf.push_static(">");
}

/// `role="tree"` 列表本体。没有节点或搜索没有命中时换成 `role="status"` 的提示。
pub(crate) fn render_tree(markup: &TreeMarkup<'_>, sink: &mut RenderSink<'_>) {
    let index = TreeIndex::new(markup.state.nodes());
    let filter = TreeFilter::new(&index, &markup.view.search);
    if markup.state.nodes().is_empty() {
        render_status(&markup.empty_message, sink);
        return;
    }
    if filter.as_ref().is_some_and(TreeFilter::is_empty) {
        render_status(&markup.no_match_message, sink);
        return;
    }
    let focus = item::focus_id(markup, &index, filter.as_ref());
    let walk = item::Walk {
        markup,
        filter: filter.as_ref(),
        focus: focus.as_deref(),
    };
    sink.buf.push_static("<ul class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TREE_LIST.default_classes());
    sink.buf
        .push_static("\" role=\"tree\" data-livecell-tree=\"");
    sink.buf.push_attr_escaped(&markup.state.field_root());
    sink.buf.push_static("\"");
    if let Some(label) = markup.label.as_deref().filter(|label| !label.is_empty()) {
        sink.buf.push_static(" aria-label=\"");
        sink.buf.push_attr_escaped(label);
        sink.buf.push_static("\"");
    }
    if markup.state.is_multiple() || markup.state.is_checkable() {
        sink.buf.push_static(" aria-multiselectable=\"true\"");
    }
    if !markup.interactive {
        sink.buf.push_static(" aria-disabled=\"true\"");
    } else if markup.state.is_draggable() {
        sink.buf.push_static(" data-kxed-tree-draggable=\"true\"");
    }
    sink.buf.push_static(">");
    walk.nodes(markup.state.nodes(), 1, false, sink);
    sink.buf.push_static("</ul>");
}

fn render_status(message: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<p class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::TREE_STATUS.default_classes());
    sink.buf.push_static("\" role=\"status\">");
    sink.buf.push_escaped(message);
    sink.buf.push_static("</p>");
}
