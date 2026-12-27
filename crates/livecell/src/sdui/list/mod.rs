//! List：后台列表的非表格形态。每条记录渲染成带头像、标题、描述、附加区与操作的列表项，或按断点铺成卡片网格；取数、翻页与选择沿用表格同一套数据源与 URL 规则，加载中、空、取数失败与无权限四种状态各有独立的 DOM 与文案。

mod paging;
mod render;
mod state;
mod status;
#[cfg(test)]
mod tests;

pub use state::{KEY_MORE, LIST_FIELD_ROOT, ListPaging, ListState, MAX_MORE_PAGES};

use crate::sdui::action_bar::{ActionBarPosition, ActionBarTexts};
use crate::sdui::i18n::msg;
use crate::sdui::layouts::GridColumns;
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaComponent, SchemaNode, SchemaSource,
    field_api::component_asset_builders,
};
use crate::sdui::table::TableDensity;
use crate::sdui::{Assets, RenderSink, RenderSsr, RenderSsrExt};

/// 一个列表组件。它渲染 `ListState` 已经取回的记录，render 不取数；项级闭包的求值根是整条记录，批量动作的求值根是 `{"selected": [...], "count": n, "available": m}`。
pub struct List {
    state: ListState,
    label: Closure<String>,
    avatar: Option<SchemaNode>,
    title: Option<Closure<String>>,
    url: Option<Closure<String>>,
    description: Option<Closure<String>>,
    content: Option<SchemaNode>,
    extra: Option<SchemaNode>,
    actions: Option<SchemaSource>,
    bulk_actions: Option<SchemaSource>,
    selectable: bool,
    action_bar: ActionBarPosition,
    action_bar_label: Closure<String>,
    action_bar_without_close_button: Closure<bool>,
    action_bar_close_on_escape: Closure<bool>,
    grid: GridColumns,
    bordered: bool,
    density: TableDensity,
    texts: ListTexts,
    empty_actions: Option<SchemaSource>,
    assets: Assets,
}

/// 列表的全部界面文案。缺省按 page 的语言取 `sdui-*` 内置文案，产品可以整组替换。
pub struct ListTexts {
    pub loading: Closure<String>,
    pub empty: Closure<String>,
    pub empty_description: Option<Closure<String>>,
    pub error: Closure<String>,
    pub retry: Closure<String>,
    pub forbidden: Closure<String>,
    pub select_item: Closure<String>,
    pub select_all: Closure<String>,
    pub clear_selection: Closure<String>,
    /// 求值根与批量动作相同，数量从 `count` 读；缺省与 Table 的操作条同一条文案。
    pub selected_count: Closure<String>,
    pub pagination: Closure<String>,
    pub previous: Closure<String>,
    pub next: Closure<String>,
    pub more: Closure<String>,
}

impl Default for ListTexts {
    fn default() -> Self {
        Self {
            loading: msg("sdui-loading"),
            empty: msg("sdui-no-records"),
            empty_description: None,
            error: msg("sdui-list-error"),
            retry: msg("sdui-retry"),
            forbidden: msg("sdui-list-forbidden"),
            select_item: msg("sdui-select"),
            select_all: msg("sdui-select-all"),
            clear_selection: msg("sdui-clear-selection"),
            selected_count: ActionBarTexts::default().selected,
            pagination: msg("sdui-pagination"),
            previous: msg("sdui-previous"),
            next: msg("sdui-next"),
            more: msg("sdui-load-more"),
        }
    }
}

impl List {
    /// 按当前状态建列表。`SchemaComponent` 要求 'static，这里克隆一份状态；数据源是 `Arc`。
    pub fn make(state: &ListState) -> Self {
        Self {
            state: state.clone(),
            label: Closure::value(state.name().to_string()),
            avatar: None,
            title: None,
            url: None,
            description: None,
            content: None,
            extra: None,
            actions: None,
            bulk_actions: None,
            selectable: false,
            action_bar: ActionBarPosition::Bottom,
            action_bar_label: ActionBarTexts::default().label,
            action_bar_without_close_button: Closure::value(false),
            action_bar_close_on_escape: Closure::value(false),
            grid: GridColumns::default(),
            bordered: false,
            density: TableDensity::Middle,
            texts: ListTexts::default(),
            empty_actions: None,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 列表的可访问名称，缺省是列表名。同页有多个列表时要给出能区分它们的名字。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
        self
    }

    pub fn avatar(mut self, avatar: impl SchemaComponent) -> Self {
        self.avatar = Some(SchemaNode::component(avatar));
        self
    }

    closure_builders! {
        title(title: String) => Some;
        /// 标题链接。地址过 `is_safe_href` 白名单，被拒时标题渲染成纯文本。
        url(url: String) => Some;
        description(description: String) => Some;
    }

    /// 描述下方的自由内容，例如标签、进度或多行正文。
    pub fn content(mut self, content: impl SchemaComponent) -> Self {
        self.content = Some(SchemaNode::component(content));
        self
    }

    /// 项右侧的附加区，例如金额、状态或缩略图。
    pub fn extra(mut self, extra: impl SchemaComponent) -> Self {
        self.extra = Some(SchemaNode::component(extra));
        self
    }

    /// 项级操作，求值根是整条记录。
    pub fn actions(mut self, actions: impl IntoSchema) -> Self {
        self.actions = Some(actions.into_schema());
        self
    }

    /// 选中集合非空时出现在 `ActionBar` 里的批量操作。handler 用 `ListState::selection` 取应用时的集合。
    pub fn bulk_actions(mut self, actions: impl IntoSchema) -> Self {
        self.bulk_actions = Some(actions.into_schema());
        self.selectable = true;
        self
    }

    pub fn selectable(mut self) -> Self {
        self.selectable = true;
        self
    }

    /// 批量操作条浮在视口底部（缺省居中，也可靠行首或行尾）还是放在列表上方。
    pub fn action_bar_position(mut self, position: ActionBarPosition) -> Self {
        self.action_bar = position;
        self
    }

    /// 去掉批量操作条行尾清除选择的关闭键。
    pub fn without_action_bar_close_button(self) -> Self {
        self.without_action_bar_close_button_if(true)
    }

    pub fn without_action_bar_close_button_if(mut self, without: impl IntoClosure<bool>) -> Self {
        self.action_bar_without_close_button = without.into_closure();
        self
    }

    /// 按 Escape 清除选择并收起批量操作条。
    pub fn action_bar_close_on_escape(self) -> Self {
        self.action_bar_close_on_escape_if(true)
    }

    pub fn action_bar_close_on_escape_if(mut self, close: impl IntoClosure<bool>) -> Self {
        self.action_bar_close_on_escape = close.into_closure();
        self
    }

    /// 批量操作条的可访问名称，缺省取 `sdui-action-bar-label`。
    pub fn action_bar_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.action_bar_label = label.into_closure();
        self
    }

    /// 卡片网格：基础列数，缺省的更宽断点沿用这一档。
    pub fn grid(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.grid.base = Some(columns.into_closure());
        self
    }

    pub fn grid_sm(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.grid.small = Some(columns.into_closure());
        self
    }

    pub fn grid_md(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.grid.medium = Some(columns.into_closure());
        self
    }

    pub fn grid_lg(mut self, columns: impl IntoClosure<u8>) -> Self {
        self.grid.large = Some(columns.into_closure());
        self
    }

    value_builders! {
        /// 列表外框与项之间的分隔线。卡片网格本身带边框，不受它影响。
        bordered() => bordered = true;
        /// 列表项留白，与表格同一套三档，缺省 `Middle`（上下 12）。
        density(density: TableDensity) => density = density;
        /// 整组替换界面文案。
        texts(texts: ListTexts) => texts = texts;
    }

    /// 空状态里的引导操作，例如「新建」。
    pub fn empty_actions(mut self, actions: impl IntoSchema) -> Self {
        self.empty_actions = Some(actions.into_schema());
        self
    }

    fn is_grid(&self) -> bool {
        self.grid.base.is_some()
            || self.grid.small.is_some()
            || self.grid.medium.is_some()
            || self.grid.large.is_some()
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }
}

impl RenderSsr for List {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        render::render(self, &ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for List {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render::render(self, ctx, sink);
    }
}

pub(crate) fn list_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/list.css")
}
