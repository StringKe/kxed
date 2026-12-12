//! 详情页内嵌多 Tab 关联子表管理器：支持 `?relation=` URL 同步、懒加载当前激活 Tab、角标计数与子表内直接操作，与独立路由 `RelationPages` 共存。

use crate::fly::i18n;
use crate::fly::resource::hook_bridge::{self, RelationsHooks};
use crate::fly::resource::{ListPage, ResourceContract, ResourceRoutes};
use crate::sdui::{
    push_style, ComponentBox, ComponentEvent, ComponentFuture, ComponentOperation, EventCtx,
    Language, LiveResult, MountCtx, RenderCtx, RenderSink, Style, Text, Viewer,
};
use kxed_view::{view, Lazy};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// 详情页 URL 上表示当前激活关联子表的查询参数键名（`?relation=<slug>`）。
pub const RELATION_QUERY_KEY: &str = "relation";
/// 页内事件切换关联子表的动作名，参数为 `[slug]`。
pub const ACTION_SELECT_RELATION: &str = "$resource.relation.select";

type ChildFactory<O> = Arc<dyn Fn(O) -> ComponentBox + Send + Sync>;
type BadgeLoader<O> =
    Arc<dyn Fn(&O, &Viewer) -> ComponentFuture<'static, Option<usize>> + Send + Sync>;

/// 详情页下方的单个内嵌关联子表定义。
pub struct EmbeddedRelation<O> {
    slug: String,
    label: Text,
    badge_static: Option<usize>,
    badge_loader: Option<BadgeLoader<O>>,
    factory: ChildFactory<O>,
}

impl<O: Clone + Send + Sync + 'static> EmbeddedRelation<O> {
    /// 用子资源工厂声明一个内嵌关联 Tab，默认使用子资源的 `ResourceContract::routes()`。
    pub fn new<C: ResourceContract>(
        slug: impl Into<String>,
        label: impl Into<Text>,
        factory: impl Fn(O) -> C + Send + Sync + 'static,
    ) -> Self {
        Self::configured(slug, label, move |owner| ListPage::make(factory(owner)))
    }

    /// 绑定父记录作用域的路由（例如 `/projects/{id}/notes`），详情页内嵌子表与独立路由可共用同一套子资源。
    pub fn with_routes<C: ResourceContract>(
        slug: impl Into<String>,
        label: impl Into<Text>,
        routes: impl Fn(&O) -> ResourceRoutes + Send + Sync + 'static,
        factory: impl Fn(O) -> C + Send + Sync + 'static,
    ) -> Self {
        Self::configured(slug, label, move |owner| {
            let bound = routes(&owner);
            ListPage::with_routes(factory(owner), bound)
        })
    }

    /// 完全自定义内嵌 `ListPage<C>`（如设置默认排序、行目标、顶部汇总或保留全部写操作）。
    pub fn configured<C: ResourceContract>(
        slug: impl Into<String>,
        label: impl Into<Text>,
        build: impl Fn(O) -> ListPage<C> + Send + Sync + 'static,
    ) -> Self {
        let slug = slug.into();
        assert!(
            !slug.is_empty()
                && slug
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "embedded relation slug must be a nonempty identifier"
        );
        Self {
            slug,
            label: label.into(),
            badge_static: None,
            badge_loader: None,
            factory: Arc::new(move |owner| ComponentBox::new(build(owner))),
        }
    }

    /// 设置静态角标计数。
    pub fn badge(mut self, count: usize) -> Self {
        self.badge_static = Some(count);
        self
    }

    /// 设置异步动态角标计数加载器，按当前父记录与 viewer 计算。
    pub fn badge_count<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&O, &Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<usize>> + Send + 'static,
    {
        self.badge_loader = Some(Arc::new(move |owner, viewer| {
            Box::pin(loader(owner, viewer))
        }));
        self
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    async fn resolve_badge(&self, owner: &O, viewer: &Viewer) -> Option<usize> {
        if let Some(loader) = &self.badge_loader {
            loader(owner, viewer).await
        } else {
            self.badge_static
        }
    }
}

/// 详情页持有的内嵌关联子表状态：仅在 Tab 激活时构造并挂载对应子表组件。
pub(crate) struct EmbeddedRelationsState<O> {
    tabs: Vec<EmbeddedRelation<O>>,
    active: usize,
    badges: Vec<Option<usize>>,
    mounted: Vec<Option<ComponentBox>>,
    path: String,
    query: Option<String>,
    owner: Option<O>,
    language: Language,
}

impl<O> Default for EmbeddedRelationsState<O> {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            badges: Vec::new(),
            mounted: Vec::new(),
            path: String::new(),
            query: None,
            owner: None,
            language: Language::default(),
        }
    }
}

impl<O: Clone + Send + Sync + 'static> EmbeddedRelationsState<O> {
    pub(crate) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub(crate) fn push(&mut self, relation: EmbeddedRelation<O>) {
        self.tabs.push(relation);
        self.badges.push(None);
        self.mounted.push(None);
    }

    pub(crate) fn clear(&mut self) {
        self.owner = None;
        self.mounted.iter_mut().for_each(|slot| *slot = None);
        self.badges.iter_mut().for_each(|slot| *slot = None);
    }

    pub(crate) fn active_slug(&self) -> Option<&str> {
        self.tabs.get(self.active).map(EmbeddedRelation::slug)
    }

    pub(crate) async fn mount(&mut self, owner: O, ctx: &mut MountCtx<'_>) -> LiveResult {
        if self.tabs.is_empty() {
            return Ok(());
        }
        self.path = ctx.path().to_string();
        self.query = ctx.query().map(str::to_string);
        self.language = ctx.language();
        self.owner = Some(owner.clone());
        self.active = resolve_active_index(&self.tabs, self.query.as_deref());
        self.mounted = (0..self.tabs.len()).map(|_| None).collect();
        self.refresh_badges(&owner, ctx.viewer()).await;
        self.ensure_mounted_with_ctx(self.active, &owner, ctx).await
    }

    pub(crate) async fn dispatch_event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        if self.tabs.is_empty() || self.owner.is_none() {
            return Ok(false);
        }
        if event.target == ACTION_SELECT_RELATION {
            if let ComponentOperation::Call { params, .. } = &event.operation {
                if let Some(slug) = params.first().and_then(Value::as_str) {
                    return self.select(slug, ctx).await;
                }
            }
            return Ok(false);
        }
        let Some(child) = self.mounted.get_mut(self.active).and_then(Option::as_mut) else {
            return Ok(false);
        };
        child.event(event, ctx).await?;
        if let Some(owner) = self.owner.clone() {
            self.refresh_active_badge(&owner, ctx.viewer()).await;
        }
        Ok(true)
    }

    pub(crate) fn render(
        &self,
        ctx: RenderCtx<'_>,
        owner_id: Option<&str>,
        hooks: &RelationsHooks,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        if self.tabs.is_empty() || self.owner.is_none() {
            return false;
        }
        hooks.before.write_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        let active_slug = self.active_slug().unwrap_or_default();
        let child_ctx = hook_bridge::with_parent_id(ctx, owner_id);
        let tab_items: Vec<(String, String, &str, &str, Option<usize>)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let (url, _) = with_relation_query(&self.path, self.query.as_deref(), &tab.slug);
                let label = i18n::label(&self.language, &tab.label);
                let selected = if index == self.active { "true" } else { "false" };
                let badge = self.badges.get(index).copied().flatten();
                (url, label, tab.slug.as_str(), selected, badge)
            })
            .collect();

        sink.render(view! {
            <div class="kxed-tabs kxed-embedded-relations" data-kxed-embedded-relations="true">
                <div class="kxed-tab-list" role="tablist" data-livecell-tabs="">
                    {Lazy::new(|s: &mut RenderSink<'_>| hooks.tabs_start.write_to(s))}
                    @for (url, label, slug, selected, badge) in &tab_items key=*slug {
                        <a
                            href=url
                            class="kxed-tab"
                            role="tab"
                            aria-selected=*selected
                            data-livecell-navigate="true"
                            data-kxed-relation=*slug
                        >
                            <span>{label}</span>
                            @if let Some(count) = *badge {
                                <span
                                    class="kxed-badge"
                                    data-kxed-relation-badge=*slug
                                    data-variant="light"
                                >
                                    {count}
                                </span>
                            }
                        </a>
                    }
                    {Lazy::new(|s: &mut RenderSink<'_>| hooks.tabs_end.write_to(s))}
                </div>
                <div
                    class="kxed-tab-panel"
                    role="tabpanel"
                    data-kxed-relation-panel=active_slug
                >
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        if let Some(child) = self.mounted.get(self.active).and_then(Option::as_ref) {
                            child.render(child_ctx, s);
                        }
                    })}
                </div>
            </div>
        });
        hooks.after.write_to(sink);
        true
    }

    pub(crate) fn styles(&self) -> Vec<Style> {
        self.mounted
            .get(self.active)
            .and_then(Option::as_ref)
            .map(ComponentBox::styles)
            .unwrap_or_default()
    }

    async fn select(&mut self, slug: &str, ctx: &mut EventCtx<'_>) -> LiveResult<bool> {
        let Some(index) = self.tabs.iter().position(|tab| tab.slug == slug) else {
            return Ok(false);
        };
        if self.owner.is_none() {
            return Ok(false);
        }
        self.active = index;
        let (url, query) = with_relation_query(&self.path, self.query.as_deref(), slug);
        self.query = Some(query);
        ctx.navigate(url);
        Ok(true)
    }

    async fn ensure_mounted_with_ctx(
        &mut self,
        index: usize,
        owner: &O,
        ctx: &mut MountCtx<'_>,
    ) -> LiveResult {
        if self.mounted[index].is_none() {
            let mut child = (self.tabs[index].factory)(owner.clone());
            child.mount(ctx).await?;
            self.mounted[index] = Some(child);
        }
        Ok(())
    }

    async fn refresh_badges(&mut self, owner: &O, viewer: &Viewer) {
        self.badges = futures_util::future::join_all(
            self.tabs.iter().map(|tab| tab.resolve_badge(owner, viewer)),
        )
        .await;
    }

    async fn refresh_active_badge(&mut self, owner: &O, viewer: &Viewer) {
        if let Some(tab) = self
            .tabs
            .get(self.active)
            .filter(|tab| tab.badge_loader.is_some())
        {
            self.badges[self.active] = tab.resolve_badge(owner, viewer).await;
        }
    }
}

fn resolve_active_index<O>(tabs: &[EmbeddedRelation<O>], query: Option<&str>) -> usize {
    parse_relation_query(query)
        .and_then(|req| tabs.iter().position(|tab| tab.slug == req))
        .unwrap_or(0)
}

/// 从 URL query 解析 `relation` 参数值。
pub fn parse_relation_query(query: Option<&str>) -> Option<String> {
    let raw = query?.trim_start_matches('?');
    if raw.is_empty() {
        return None;
    }
    form_urlencoded::parse(raw.as_bytes())
        .find(|(key, _)| key == RELATION_QUERY_KEY)
        .map(|(_, value)| value.into_owned())
        .filter(|value| !value.is_empty())
}

/// 在保留其余查询参数的前提下写入或更新 `relation=<slug>`。
pub fn with_relation_query(path: &str, query: Option<&str>, slug: &str) -> (String, String) {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    if let Some(raw) = query.map(|q| q.trim_start_matches('?')) {
        for (key, value) in form_urlencoded::parse(raw.as_bytes()) {
            if key != RELATION_QUERY_KEY {
                serializer.append_pair(&key, &value);
            }
        }
    }
    serializer.append_pair(RELATION_QUERY_KEY, slug);
    let encoded = serializer.finish();
    (format!("{path}?{encoded}"), encoded)
}
