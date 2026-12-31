//! Tabs：默认形态是纯客户端的 Alpine 局部状态，切换零往返但不可分享也不可回退。
//! `persist_tab` 把当前页签换成 URL 状态，页签变成 `data-livecell-navigate` 链接，换进程重挂后仍停在同一页；两种形态都渲染全部面板，整张表单因此始终完整提交。

mod chrome;
mod filter_row;
mod group;
mod render;
mod tab;

use super::builders::{layout_condition_builders, layout_visibility_builders};
use super::span::token;
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, IntoClosure, SchemaComponent, Size, Surface,
    field_api::component_asset_builders,
};
use crate::sdui::{Assets, PreEscaped};

pub(super) use filter_row::FilterRow;
pub use tab::Tab;
pub(super) use tab::TabMark;

/// 页签条的外观：下划线、卡片，或带关闭按钮的可编辑卡片。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabsType {
    #[default]
    Line,
    Card,
    EditableCard,
}

/// 页签条相对面板的位置。`Start` 与 `End` 是纵向页签条，跟随书写方向。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabPlacement {
    #[default]
    Top,
    Bottom,
    Start,
    End,
}

impl TabPlacement {
    const fn class(self) -> Option<&'static str> {
        match self {
            Self::Top => None,
            Self::Bottom => Some("kxed-tabs-bottom"),
            Self::Start => Some("kxed-tabs-start"),
            Self::End => Some("kxed-tabs-end"),
        }
    }

    const fn vertical(self) -> bool {
        matches!(self, Self::Start | Self::End)
    }
}

pub struct Tabs {
    name: Closure<String>,
    tabs: Vec<Tab>,
    active: Closure<usize>,
    persist: bool,
    path: String,
    query: String,
    kind: TabsType,
    placement: TabPlacement,
    size: Closure<Size>,
    surface: Closure<Surface>,
    pub(super) compact: Closure<bool>,
    pub(super) contained: Closure<bool>,
    pub(super) label: Option<Closure<String>>,
    pub(super) tooltip: Option<Closure<String>>,
    pub(super) hint: Option<Closure<String>>,
    pub(super) helper_text: Option<Closure<String>>,
    pub(super) required: Closure<bool>,
    pub(super) mark_as_required: Option<Closure<bool>>,
    pub(super) visible: Closure<bool>,
    pub(super) visible_when: Option<Condition>,
    pub(crate) auto_hide_child_labels: Closure<bool>,
    extra: Option<Closure<PreEscaped<String>>>,
    close_action: Option<String>,
    close_label: Closure<String>,
    add_action: Option<String>,
    add_label: Closure<String>,
    /// 用 `with_group_filter` 拆出了筛选那一排。
    pub(super) filtered: bool,
    group_labels_off: Closure<bool>,
    active_group: Closure<Option<String>>,
    span: ColumnSpan,
    assets: Assets,
}

impl Tabs {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            tabs: Vec::new(),
            active: Closure::value(0),
            persist: false,
            path: String::new(),
            query: String::new(),
            kind: TabsType::Line,
            placement: TabPlacement::Top,
            size: Closure::value(Size::Sm),
            surface: Closure::value(Surface::default()),
            compact: Closure::value(false),
            contained: Closure::value(false),
            label: None,
            tooltip: None,
            hint: None,
            helper_text: None,
            required: Closure::value(false),
            mark_as_required: None,
            visible: Closure::value(true),
            visible_when: None,
            auto_hide_child_labels: Closure::value(false),
            extra: None,
            close_action: None,
            close_label: crate::sdui::i18n::msg("sdui-close"),
            add_action: None,
            add_label: crate::sdui::i18n::msg("sdui-tabs-add"),
            filtered: false,
            group_labels_off: Closure::value(false),
            active_group: Closure::value(None),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    layout_visibility_builders!();
    layout_condition_builders!();

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// 没有 URL 取值时用哪一个页签。
    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
        self
    }

    /// 拆出按组筛选的一排普通页签，与本组页签分别放进 Schema，中间可以隔着别的分节；`all_label` 是显示全部页签的那一个。切换只在浏览器里进行，收起的页签照常提交；没有分组的页签只在「全部」下显示。
    /// 这一排取此刻的页签、`active_group` 与跨列，因此放在链式调用的最后。不能与 `persist_tab` 同用：那种页签是链接，切组换页签会变成一次导航，渲染时 panic。
    pub fn with_group_filter(
        mut self,
        all_label: impl IntoClosure<String>,
    ) -> (impl SchemaComponent, Self) {
        self.filtered = true;
        let items = self
            .tabs
            .iter()
            .map(|tab| (tab.visible.clone(), tab.group.clone()))
            .collect();
        let row = FilterRow {
            name: self.name.clone(),
            all_label: all_label.into_closure(),
            items,
            active_group: self.active_group.clone(),
            visible: self.visible.clone(),
            visible_when: self.visible_when.clone(),
            span: self.span.clone(),
        };
        (row, self)
    }

    /// 用了 `with_group_filter` 时首次显示哪一组；`None` 或没有这个组名时显示全部。`active` 不在这组时改选这组第一个可用页签。
    pub fn active_group(mut self, name: impl IntoClosure<Option<String>>) -> Self {
        self.active_group = name.into_closure();
        self
    }

    /// 不显示组名，只靠外框底色区分；读屏仍读得到组名。
    pub fn without_group_labels(self) -> Self {
        self.without_group_labels_if(true)
    }

    pub fn without_group_labels_if(mut self, off: impl IntoClosure<bool>) -> Self {
        self.group_labels_off = off.into_closure();
        self
    }

    /// 当前页签进 URL。必须同时用 `location` 交出本次请求的地址，否则链接只带得动自己这一个键，同页其他查询参数会在切换时丢掉。
    pub fn persist_tab(mut self) -> Self {
        self.persist = true;
        self
    }

    /// 本次渲染的地址。组件在 mount、Navigate 与 Remount 三条路径上都交同一份，页签因此不依赖任何进程内残留。
    pub fn location(mut self, path: impl Into<String>, query: Option<&str>) -> Self {
        self.path = path.into();
        self.query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self
    }

    /// 卡片外观的页签条。
    pub fn card(mut self) -> Self {
        self.kind = TabsType::Card;
        self
    }

    /// 可编辑卡片：每个可关闭的页签带一个关闭按钮，点击或在页签上按 Delete 发出 `action`，参数是该页签的 slug。组件在 `event` 里从自己的页签集合中删掉它，再按需调整当前页签。
    pub fn editable_card(mut self, close_action: impl Into<String>) -> Self {
        self.kind = TabsType::EditableCard;
        self.close_action = Some(close_action.into());
        self
    }

    /// 页签条末尾的新增按钮，只在可编辑卡片形态下渲染。
    pub fn add_action(mut self, action: impl Into<String>) -> Self {
        self.add_action = Some(action.into());
        self
    }

    pub fn close_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.close_label = label.into_closure();
        self
    }

    pub fn add_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.add_label = label.into_closure();
        self
    }

    pub fn placement(mut self, placement: TabPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 收紧页签条与面板间距，用于单字段多语言切换等紧凑场景。
    pub fn compact(self) -> Self {
        self.compact_if(true)
    }

    pub fn compact_if(mut self, compact: impl IntoClosure<bool>) -> Self {
        self.compact = compact.into_closure();
        self
    }

    /// 显式容器边界：在嵌套场景下保留带浅底头部栏的独立卡片外框。
    pub fn contained(self) -> Self {
        self.contained_if(true)
    }

    pub fn contained_if(mut self, contained: impl IntoClosure<bool>) -> Self {
        self.contained = contained.into_closure();
        self
    }

    pub fn required(self) -> Self {
        self.required_if(true)
    }

    pub fn required_if(mut self, required: impl IntoClosure<bool>) -> Self {
        self.required = required.into_closure();
        self
    }

    /// 只控制标题星号，不改子字段的必填校验。
    pub fn mark_as_required(self) -> Self {
        self.mark_as_required_if(true)
    }

    pub fn mark_as_required_if(mut self, marked: impl IntoClosure<bool>) -> Self {
        self.mark_as_required = Some(marked.into_closure());
        self
    }

    closure_builders! {
        /// 页签的高度、字号与内边距档位，高度与同档按钮相同；只作用于页签条，面板正文不受影响。
        size(size: Size);
        /// 页签条加面板整体的外框，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里无外框。与 `card()` 不同，后者只改页签头的样式。
        surface(surface: Surface);
        /// 页签条另一端的额外内容，例如操作按钮。
        extra(extra: PreEscaped<String>) => Some;
        /// 字段级外层标题，配置后在页签条上方渲染字段头并关联 `tablist` 的 `aria-labelledby`。
        label(label: String) => Some;
        /// 标题后的问号提示说明。
        tooltip(tooltip: String) => Some;
        /// 标题右侧的简短提示文字。
        hint(hint: String) => Some;
        /// 渲染在全部面板下方的辅助说明文字。
        helper_text(helper_text: String) => Some;
    }

    pub(super) fn is_marked_required(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.mark_as_required
            .as_ref()
            .map_or_else(|| self.required.get(ctx), |marked| marked.get(ctx))
    }

    /// 本组页签在 URL 里占用的键，形如 `settings_tab`。
    pub fn url_key(&self, ctx: &ClosureCtx<'_>) -> String {
        tab_url_key(&self.name.get(ctx))
    }

    pub(super) fn with_span(mut self, span: ColumnSpan) -> Self {
        self.span = span;
        self
    }
}

/// 一组页签在 URL 里占用的键名后缀，完整键形如 `settings_tab`。
pub const TAB_KEY: &str = "tab";

/// 一组页签在 URL 里占用的键。多组页签同页时用组名做前缀隔开。
pub fn tab_url_key(name: &str) -> String {
    format!("{}_{TAB_KEY}", token(name, "tabs"))
}
