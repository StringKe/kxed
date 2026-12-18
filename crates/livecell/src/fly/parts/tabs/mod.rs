//! URL 同步的导航/维度切换 Tab 积木：渲染无卡片外框的 `tabs.css` 标签条，天然协同表单未保存离开确认。

mod query;

pub use query::{parse_tab_query, with_tab_query};

use crate::fly::i18n;
use crate::sdui::{
    push_style, ComponentEvent, ComponentOperation, EventCtx, IntoIcon, MountCtx, PreEscaped,
    RenderCtx, RenderSink, Text,
};
use kxed_view::{view, Lazy, RenderSsr};
use serde_json::Value;

/// 页内事件切换页面 Tab 的默认动作名，参数为 `[slug]`。
pub const ACTION_SELECT_PAGE_TAB: &str = "$page.tab.select";

/// 单个页面 Tab 项定义：支持本地化文案、可选角标、图标与禁用状态。
#[derive(Clone)]
pub struct PageTabItem {
    slug: String,
    label: Text,
    badge: Option<Text>,
    icon: Option<PreEscaped<String>>,
    disabled: bool,
}

impl PageTabItem {
    pub fn new(slug: impl Into<String>, label: impl Into<Text>) -> Self {
        let slug = slug.into();
        assert!(
            !slug.is_empty()
                && slug
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "page tab slug must be a nonempty identifier"
        );
        Self {
            slug,
            label: label.into(),
            badge: None,
            icon: None,
            disabled: false,
        }
    }

    #[must_use]
    pub fn badge(mut self, badge: impl Into<Text>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    #[must_use]
    pub fn badge_count(self, count: usize) -> Self {
        self.badge(count.to_string())
    }

    #[must_use]
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.icon = Some(icon.into_icon());
        self
    }

    /// 控制该标签页是否禁用；禁用项不可点击，也不会作为默认回退项选中。
    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    pub fn label(&self) -> &Text {
        &self.label
    }

    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }
}

/// 独立 URL 同步 Tab 控制器：支持自定义 query key（默认 `"tab"`）、单维度隐藏与保留其他 query 参数。
#[derive(Clone)]
pub struct PageTabs {
    query_key: String,
    select_action: String,
    items: Vec<PageTabItem>,
    active: Option<usize>,
    hide_when_single: bool,
    reset_query_keys: Vec<String>,
    path: String,
    query: Option<String>,
}

impl PageTabs {
    pub fn new(items: impl IntoIterator<Item = PageTabItem>) -> Self {
        let items: Vec<PageTabItem> = items.into_iter().collect();
        let active = default_active_index(&items);
        Self {
            query_key: "tab".to_owned(),
            select_action: ACTION_SELECT_PAGE_TAB.to_owned(),
            items,
            active,
            hide_when_single: false,
            reset_query_keys: Vec::new(),
            path: String::new(),
            query: None,
        }
    }

    /// 设置 URL 查询参数名（如 `"market"`、`"line"`），默认 `"tab"`。
    #[must_use]
    pub fn query_key(mut self, key: impl Into<String>) -> Self {
        let key = key.into();
        assert!(!key.is_empty(), "page tabs query_key must not be empty");
        self.query_key = key;
        self
    }

    /// 只有一个可选维度时省略标签栏，避免无意义的单页签占位。
    #[must_use]
    pub fn without_single_tab_bar(mut self) -> Self {
        self.hide_when_single = true;
        self
    }

    /// 自定义程序化事件切换的动作名（默认 `"$page.tab.select"`）。
    #[must_use]
    pub fn select_action(mut self, action: impl Into<String>) -> Self {
        self.select_action = action.into();
        self
    }

    /// 切换标签时顺带清除的附加查询参数（如附属表的分页键），其余参数照常保留。
    #[must_use]
    pub fn reset_query_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.reset_query_keys = keys.into_iter().map(Into::into).collect();
        self
    }

    /// 在 `mount` 阶段同步当前路径、query 与激活标签。
    pub fn sync_mount(&mut self, ctx: &MountCtx<'_>) {
        self.sync_location(ctx.path(), ctx.query());
    }

    /// 从任意路径与 query string 解析当前激活项，未知或禁用项自动回退首个可用项。
    pub fn sync_location(&mut self, path: &str, query: Option<&str>) {
        self.path = path.to_owned();
        self.query = query
            .map(|q| q.trim_start_matches('?').to_owned())
            .filter(|q| !q.is_empty());
        self.active = resolve_active_index(&self.items, self.query.as_deref(), &self.query_key);
    }

    /// 动态替换标签列表（例如按当前 viewer 加载市场维度后）并按已有 query 重新计算激活项。
    pub fn set_items(&mut self, items: impl IntoIterator<Item = PageTabItem>) {
        self.items = items.into_iter().collect();
        self.active = resolve_active_index(&self.items, self.query.as_deref(), &self.query_key);
    }

    pub fn query_key_name(&self) -> &str {
        &self.query_key
    }

    pub fn items(&self) -> &[PageTabItem] {
        &self.items
    }

    pub fn active(&self) -> Option<&PageTabItem> {
        self.active.and_then(|idx| self.items.get(idx))
    }

    pub fn active_slug(&self) -> Option<&str> {
        self.active().map(PageTabItem::slug)
    }

    pub const fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn is_visible(&self) -> bool {
        !self.items.is_empty() && !(self.hide_when_single && self.items.len() <= 1)
    }

    /// 生成切换到目标 `slug` 后的完整 URL，保留其他查询参数。
    pub fn url_for(&self, slug: &str) -> String {
        with_tab_query(
            &self.path,
            self.query.as_deref(),
            &self.query_key,
            slug,
            &self.reset_query_keys,
        )
        .0
    }

    /// 处理程序化切换事件（`select_action` 参数 `[slug]`），更新激活态并经 `ctx.navigate` 同步地址栏。
    pub fn handle_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Option<String> {
        if event.target != self.select_action {
            return None;
        }
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        let slug = params.first().and_then(Value::as_str)?;
        let index = self
            .items
            .iter()
            .position(|tab| tab.slug == slug && !tab.disabled)?;
        self.active = Some(index);
        let (url, query) = with_tab_query(
            &self.path,
            self.query.as_deref(),
            &self.query_key,
            slug,
            &self.reset_query_keys,
        );
        self.query = Some(query);
        ctx.navigate(url);
        Some(slug.to_owned())
    }

    /// 渲染无外框的 `tabs.css` 标签栏；链接带 `data-livecell-navigate="true"` 以协同表单离开确认。
    pub fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        Lazy::new(move |sink: &mut RenderSink<'_>| {
            self.render_to(ctx, sink);
        })
    }

    pub fn render_to(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.is_visible() {
            return;
        }
        crate::sdui::bundles::push_ui_extras(sink);
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        let query_key = self.query_key.as_str();
        let items: Vec<RenderedTab<'_>> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let selected = if self.active == Some(index) {
                    "true"
                } else {
                    "false"
                };
                RenderedTab {
                    slug: tab.slug.as_str(),
                    selected,
                    label: i18n::label(&ctx, &tab.label),
                    badge: tab.badge.as_ref().map(|b| i18n::label(&ctx, b)),
                    icon: tab.icon.clone(),
                    url: (!tab.disabled).then(|| self.url_for(&tab.slug)),
                }
            })
            .collect();
        sink.render(view! {
            <div
                class="kxed-tab-list"
                role="tablist"
                data-livecell-tabs=""
                data-kxed-page-tabs=query_key
            >
                @for item in &items key=item.slug {
                    @if let Some(href) = item.url.as_deref() {
                        <a
                            href=href
                            class="kxed-tab"
                            role="tab"
                            aria-selected=item.selected
                            data-livecell-navigate="true"
                            data-kxed-page-tab=item.slug
                        >
                            @if let Some(svg) = &item.icon {
                                {svg.clone()}
                            }
                            <span>{&item.label}</span>
                            @if let Some(text) = &item.badge {
                                <span class="kxed-badge" data-variant="light">{text}</span>
                            }
                        </a>
                    } else {
                        <button
                            type="button"
                            class="kxed-tab"
                            role="tab"
                            aria-selected="false"
                            disabled=""
                            data-kxed-page-tab=item.slug
                        >
                            @if let Some(svg) = &item.icon {
                                {svg.clone()}
                            }
                            <span>{&item.label}</span>
                            @if let Some(text) = &item.badge {
                                <span class="kxed-badge" data-variant="light">{text}</span>
                            }
                        </button>
                    }
                }
            </div>
        });
    }
}

struct RenderedTab<'a> {
    slug: &'a str,
    selected: &'static str,
    label: String,
    badge: Option<String>,
    icon: Option<PreEscaped<String>>,
    url: Option<String>,
}

fn default_active_index(items: &[PageTabItem]) -> Option<usize> {
    items
        .iter()
        .position(|tab| !tab.disabled)
        .or_else(|| (!items.is_empty()).then_some(0))
}

fn resolve_active_index(items: &[PageTabItem], query: Option<&str>, key: &str) -> Option<usize> {
    parse_tab_query(query, key)
        .and_then(|req| {
            items
                .iter()
                .position(|tab| tab.slug == req && !tab.disabled)
        })
        .or_else(|| default_active_index(items))
}
