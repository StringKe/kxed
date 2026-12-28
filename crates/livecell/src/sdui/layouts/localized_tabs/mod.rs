//! 多语言字段页签组：按语言列表批量生成 `Tabs`，以 `<field>.<locale>` 嵌套路径自动回显与提交 JSON 对象。

mod codec;

pub use codec::LocalizedLocale;

use super::builders::{layout_condition_builders, layout_visibility_builders};
use super::tabs::FilterRow;
use super::{Tab, TabPlacement, Tabs, TabsType};
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ColumnSpan, Condition, IntoClosure, IntoSchema, Schema,
    SchemaComponent, Size, Surface, field_api::component_asset_builders,
};
use crate::sdui::{Assets, RenderSink, push_assets};
use std::sync::Arc;

type LocaleSchemaBuilder = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> Schema + Send + Sync>;
type LocaleVisibleCallback = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync>;
type LocaleBadgeCallback = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> Option<String> + Send + Sync>;
type LocaleBadgeColorCallback = Arc<dyn Fn(&str, &ClosureCtx<'_>) -> Color + Send + Sync>;

/// 多语言字段组封装：传入语言列表与字段构造器，自动生成 `Tabs` 并支持 `<field>.<locale>` JSON 对象双向拆装。
pub struct LocalizedTabs {
    name: Closure<String>,
    locales: Vec<LocalizedLocale>,
    builder: LocaleSchemaBuilder,
    active: Closure<usize>,
    filtered: bool,
    group_labels_off: Closure<bool>,
    active_group: Closure<Option<String>>,
    persist: bool,
    path: String,
    query: String,
    kind: TabsType,
    placement: TabPlacement,
    size: Closure<Size>,
    surface: Closure<Surface>,
    compact: Closure<bool>,
    contained: Closure<bool>,
    auto_hide_child_labels: Closure<bool>,
    label: Option<Closure<String>>,
    tooltip: Option<Closure<String>>,
    hint: Option<Closure<String>>,
    helper_text: Option<Closure<String>>,
    required: Closure<bool>,
    mark_as_required: Option<Closure<bool>>,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    tab_visible: Option<LocaleVisibleCallback>,
    tab_badge: Option<LocaleBadgeCallback>,
    tab_badge_color: Option<LocaleBadgeColorCallback>,
    badge_color: Option<Closure<Color>>,
    span: ColumnSpan,
    assets: Assets,
}

impl LocalizedTabs {
    /// 按语言列表和每个语种的 `Schema` 构造器生成多语言页签组。
    pub fn make<L, S, F>(
        name: impl IntoClosure<String>,
        locales: impl IntoIterator<Item = L>,
        build: F,
    ) -> Self
    where
        L: Into<LocalizedLocale>,
        S: IntoSchema,
        F: Fn(&str) -> S + Send + Sync + 'static,
    {
        let locales = locales.into_iter().map(Into::into).collect();
        let builder: LocaleSchemaBuilder = Arc::new(move |locale, ctx| {
            let source = build(locale).into_schema();
            source.get(ctx)
        });
        Self {
            name: name.into_closure(),
            locales,
            builder,
            active: Closure::value(0),
            filtered: false,
            group_labels_off: Closure::value(false),
            active_group: Closure::value(None),
            persist: false,
            path: String::new(),
            query: String::new(),
            kind: TabsType::Line,
            placement: TabPlacement::Top,
            size: Closure::value(Size::Sm),
            surface: Closure::value(Surface::default()),
            compact: Closure::value(false),
            contained: Closure::value(false),
            auto_hide_child_labels: Closure::value(false),
            label: None,
            tooltip: None,
            hint: None,
            helper_text: None,
            required: Closure::value(false),
            mark_as_required: None,
            visible: Closure::value(true),
            visible_when: None,
            tab_visible: None,
            tab_badge: None,
            tab_badge_color: None,
            badge_color: None,
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    /// 单字段多语言快捷构造器：默认开启紧凑字段模式（`compact`、`Size::Xs`、`Surface::Plain`、自动隐藏子字段重复 label），调用方仍可链式覆写。
    pub fn field<L, C, F>(
        field_name: impl Into<String>,
        locales: impl IntoIterator<Item = L>,
        build: F,
    ) -> Self
    where
        L: Into<LocalizedLocale>,
        C: SchemaComponent,
        F: Fn(String, &str) -> C + Send + Sync + 'static,
    {
        let base = field_name.into();
        let tab_name = format!("{base}_locales");
        let mut tabs = Self::make(tab_name, locales, move |locale| {
            let path = Self::field_path(&base, locale);
            Schema::new().component(build(path, locale))
        });
        tabs.compact = Closure::value(true);
        tabs.size = Closure::value(Size::Xs);
        tabs.surface = Closure::value(Surface::Plain);
        tabs.auto_hide_child_labels = Closure::value(true);
        tabs
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    layout_visibility_builders!();
    layout_condition_builders!();

    /// 同 [`Tabs::with_group_filter`]。
    pub fn with_group_filter(
        mut self,
        all_label: impl IntoClosure<String>,
    ) -> (impl SchemaComponent, Self) {
        self.filtered = true;
        let items = self
            .locales
            .iter()
            .map(|locale| {
                let visible = match &self.tab_visible {
                    Some(cb) => {
                        let (cb, code) = (Arc::clone(cb), locale.code.clone());
                        Closure::new(move |ctx| cb(&code, ctx))
                    }
                    None => Closure::value(true),
                };
                (visible, locale.group.clone().map(Closure::value))
            })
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

    pub fn without_group_labels(self) -> Self {
        self.without_group_labels_if(true)
    }

    pub fn without_group_labels_if(mut self, off: impl IntoClosure<bool>) -> Self {
        self.group_labels_off = off.into_closure();
        self
    }

    /// 关闭 `LocalizedTabs::field` 默认的「自动隐藏子字段重复 label」行为，保留面板内字段自己的可见 label。
    pub fn without_auto_hidden_labels(self) -> Self {
        self.without_auto_hidden_labels_if(true)
    }

    pub fn without_auto_hidden_labels_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.auto_hide_child_labels = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn compact(self) -> Self {
        self.compact_if(true)
    }

    pub fn compact_if(mut self, compact: impl IntoClosure<bool>) -> Self {
        self.compact = compact.into_closure();
        self
    }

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

    pub fn mark_as_required(self) -> Self {
        self.mark_as_required_if(true)
    }

    pub fn mark_as_required_if(mut self, marked: impl IntoClosure<bool>) -> Self {
        self.mark_as_required = Some(marked.into_closure());
        self
    }

    pub fn persist_tab(mut self) -> Self {
        self.persist = true;
        self
    }

    pub fn location(mut self, path: impl Into<String>, query: Option<&str>) -> Self {
        self.path = path.into();
        self.query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self
    }

    pub fn card(mut self) -> Self {
        self.kind = TabsType::Card;
        self
    }

    pub fn placement(mut self, placement: TabPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 按 locale 动态控制单个页签的可见性。
    pub fn tab_visible<F>(mut self, visible: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    {
        self.tab_visible = Some(Arc::new(visible));
        self
    }

    /// 按 locale 动态生成页签角标文字；返回 `None` 或空串时不渲染。
    pub fn tab_badge<F>(mut self, badge: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> Option<String> + Send + Sync + 'static,
    {
        self.tab_badge = Some(Arc::new(badge));
        self
    }

    /// 按 locale 动态决定页签角标语义色，优先于 [`Self::badge_color`]。
    pub fn tab_badge_color<F>(mut self, color: F) -> Self
    where
        F: Fn(&str, &ClosureCtx<'_>) -> Color + Send + Sync + 'static,
    {
        self.tab_badge_color = Some(Arc::new(color));
        self
    }

    closure_builders! {
        active(active: usize);
        active_group(active_group: Option<String>);
        size(size: Size);
        surface(surface: Surface);
        label(label: String) => Some;
        tooltip(tooltip: String) => Some;
        hint(hint: String) => Some;
        helper_text(helper_text: String) => Some;
        badge_color(badge_color: Color) => Some;
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let tabs = self.locales.iter().map(|locale| {
            let (builder, code) = (Arc::clone(&self.builder), locale.code.clone());
            let mut tab = Tab::make(locale.label.clone())
                .slug(locale.code.clone())
                .schema(move |c: &ClosureCtx<'_>| builder(&code, c));
            if let Some(group) = &locale.group {
                tab = tab.group(group);
            }
            if let Ok(parsed) = kxed_i18n::Locale::parse(&locale.code) {
                tab = tab.locale(parsed);
            }
            if let Some(cb) = &self.tab_visible {
                let (cb, code) = (Arc::clone(cb), locale.code.clone());
                tab = tab.visible(Closure::new(move |c| cb(&code, c)));
            }
            if let Some(cb) = &self.tab_badge {
                let (cb, code) = (Arc::clone(cb), locale.code.clone());
                tab = tab.badge(Closure::new(move |c| cb(&code, c).unwrap_or_default()));
            }
            if let Some(cb) = &self.tab_badge_color {
                let (cb, code) = (Arc::clone(cb), locale.code.clone());
                tab = tab.badge_color(Closure::new(move |c| cb(&code, c)));
            } else if let Some(color) = &self.badge_color {
                tab = tab.badge_color(color.clone());
            }
            tab
        });
        let mut inner = Tabs::make(self.name.get(ctx))
            .tabs(tabs)
            .active(self.active.clone())
            .active_group(self.active_group.clone())
            .placement(self.placement)
            .size(self.size.clone())
            .surface(self.surface.clone())
            .without_group_labels_if(self.group_labels_off.clone())
            .with_span(self.span.clone());
        inner.filtered = self.filtered;
        inner.compact = self.compact.clone();
        inner.contained = self.contained.clone();
        inner.auto_hide_child_labels = self.auto_hide_child_labels.clone();
        inner.label = self.label.clone();
        inner.tooltip = self.tooltip.clone();
        inner.hint = self.hint.clone();
        inner.helper_text = self.helper_text.clone();
        inner.required = self.required.clone();
        inner.mark_as_required = self.mark_as_required.clone();
        inner.visible = self.visible.clone();
        inner.visible_when = self.visible_when.clone();
        if self.persist {
            inner = inner
                .persist_tab()
                .location(self.path.clone(), Some(self.query.as_str()));
        }
        if self.kind == TabsType::Card {
            inner = inner.card();
        }
        inner.render_with_context(ctx, sink);
        push_assets(sink, &self.assets);
    }
}
