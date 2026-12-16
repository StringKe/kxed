//! Tabs：默认形态是纯客户端的 Alpine 局部状态，切换零往返但不可分享也不可回退。
//! `persist_tab` 把当前页签换成 URL 状态，页签变成 `data-livecell-navigate` 链接，换进程重挂后仍停在同一页；两种形态都渲染全部面板，整张表单因此始终完整提交。

mod render;

use super::span::token;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, IntoClosure, IntoSchema,
    Schema, SchemaSource, Size, Surface,
};
use crate::sdui::{Assets, PreEscaped};

pub struct Tab {
    label: Closure<String>,
    slug: Option<Closure<String>>,
    schema: SchemaSource,
    disabled: Closure<bool>,
    closable: Closure<bool>,
    dir: Option<&'static str>,
}

impl Tab {
    /// 面板内容的书写方向，只给语言页签用：同一页里各语言的方向可以不同；代码不是合法 BCP 47（如 `zh.CN`）时不调用，继承页面方向。
    pub(crate) fn dir(mut self, dir: &'static str) -> Self {
        self.dir = Some(dir);
        self
    }

    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            slug: None,
            schema: Schema::new().into_schema(),
            disabled: Closure::value(false),
            closable: Closure::value(true),
            dir: None,
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 本页签在 URL 里的取值，也是关闭 action 收到的参数。缺省是下标，声明之后地址变成可读的 `?settings_tab=security`。
    pub fn slug(mut self, slug: impl IntoClosure<String>) -> Self {
        self.slug = Some(slug.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    /// 可编辑卡片形态下本页签不带关闭按钮；缺省每个页签都能关闭。
    pub fn without_close_button(self) -> Self {
        self.without_close_button_if(true)
    }

    pub fn without_close_button_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.closable = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    fn slug_value(&self, index: usize, ctx: &ClosureCtx<'_>) -> String {
        match &self.slug {
            Some(slug) => token(&slug.get(ctx), "tab"),
            None => index.to_string(),
        }
    }
}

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
    extra: Option<Closure<PreEscaped<String>>>,
    close_action: Option<String>,
    close_label: Closure<String>,
    add_action: Option<String>,
    add_label: Closure<String>,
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
            extra: None,
            close_action: None,
            close_label: crate::sdui::i18n::msg("sdui-close"),
            add_action: None,
            add_label: crate::sdui::i18n::msg("sdui-tabs-add"),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// 没有 URL 取值时用哪一个页签。
    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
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

    /// 页签的高度、字号与内边距档位，高度与同档按钮相同；只作用于页签条，面板正文不受影响。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 页签条加面板整体的外框，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里无外框。与 `card()` 不同，后者只改页签头的样式。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    /// 页签条另一端的额外内容，例如操作按钮。
    pub fn extra(mut self, extra: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.extra = Some(extra.into_closure());
        self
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
