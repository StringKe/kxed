mod context;
mod inbound;
mod launcher;
mod render;
mod shell_cache;

pub(in crate::fly::panel) use launcher::resolve_app_launcher_url;
pub(in crate::fly::panel) use render::{
    Shell, host_topbar_end_items, viewer_apps, viewer_profile, wrap_impersonation_banner,
};

use super::badges::Badges;
use super::notifications::Inbox;
use super::{AppLink, Crumb, Factory, Shared, ViewerTimezone, navigation, search};
use crate::sdui::panel::SubNavigation;
use crate::sdui::{
    ComponentBox, ComponentEvent, ComponentFuture, EventCtx, GlobalSearchState, Language,
    LiveComponent, LiveErrorKind, LiveResult, LiveResultExt, MountCtx, Navigation, QueryCtx,
    RenderCtx, RenderSsr, ResolvedNavigation, Script, StreamItem, StreamSpec, Style, TopicMessage,
    Viewer, ViewerProfile,
};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

const ACCESS_DENIED: &str = "fly-panel-denied";
pub(super) const INNER_STREAM_PREFIX: &str = "inner:";

pub(super) struct PanelPage {
    shared: Arc<Shared>,
    factory: Factory,
    crumb: Option<Crumb>,
    cluster: Option<usize>,
    /// mount 时按 `crumb` 算出的中间一段，例如从详情进入编辑时的详情。
    middle: Option<(String, String)>,
    inner: Option<ComponentBox>,
    path: String,
    /// 带查询串的本页地址，账户菜单的确认页据此返回原页。
    return_to: String,
    tenant: Option<String>,
    entries: Navigation,
    navigation: ResolvedNavigation,
    sub_navigation: Option<SubNavigation>,
    /// 授权与查询入口没有 ctx，拒绝文案按 mount 存下的语言取。
    language: Language,
    brand_name: String,
    profile: ViewerProfile,
    apps: Vec<AppLink>,
    timezone: ViewerTimezone,
    search: Option<GlobalSearchState>,
    inbox: Option<Inbox>,
    badges: Option<Badges>,
    /// 内层组件 mount 时订阅的 topic：同名 topic 也驱动角标时，消息仍要交给内层组件。
    inner_topics: Vec<String>,
    api_tokens_url: Option<String>,
    missing: bool,
    catch_all: bool,
    has_inner_page: bool,
    clear_on_forbidden_event: bool,
    forbidden_subtitle: Option<String>,
    shell_epoch: u64,
    shell_cache: std::sync::Mutex<Option<shell_cache::CachedShell>>,
}

impl LiveComponent for PanelPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.bump_shell_epoch();
        self.path = ctx.path().to_string();
        self.return_to = match ctx.query() {
            Some(query) if !query.is_empty() => format!("{}?{query}", self.path),
            _ => self.path.clone(),
        };
        self.language = ctx.language();
        let brand_ctx =
            crate::sdui::schema::ClosureCtx::empty().with_language(ctx.locale(), ctx.catalog());
        self.brand_name = self.shared.brand.name_text(&brand_ctx);
        self.middle = self.crumb.as_ref().and_then(|crumb| crumb(ctx));
        self.tenant = self
            .shared
            .tenant_parameter
            .as_ref()
            .and_then(|name| ctx.param(name))
            .map(str::to_string);
        self.api_tokens_url = self
            .shared
            .api_tokens
            .as_ref()
            .and_then(|config| config.bound_url(|name| ctx.param(name)));
        if !self.tenant_matches(ctx.viewer()) {
            self.warn_denied(ctx.viewer(), "tenant_mismatch");
            return Err(self.denied());
        }
        if !context::check_cluster_gate(&self.shared, self.cluster, ctx.viewer()).await? {
            self.warn_denied(ctx.viewer(), "cluster_gate_denied");
            return Err(self.denied());
        }
        self.entries = navigation::bind(&self.shared, ctx);
        // 权限查询失败是账户存储或业务依赖的暂时故障，不是页面缺陷：host 据此回可重试的 503。
        let Some(resolved) =
            navigation::authorize(&self.shared, &self.entries, ctx.viewer(), &self.path)
                .await
                .or_unavailable()?
        else {
            self.warn_denied(ctx.viewer(), "navigation_authorize_denied");
            return Err(self.denied());
        };
        self.navigation = resolved;
        let params = ctx.params().clone();
        let query = ctx.query().map(str::to_owned);
        let viewer = ctx.viewer();
        let (sub_navigation, timezone, profile, apps) = futures_util::join!(
            context::build_cluster_subnav(
                &self.shared,
                self.cluster,
                &self.path,
                &self.language,
                viewer,
                &params,
            ),
            context::resolve_timezone(&self.shared, viewer, query.as_deref()),
            viewer_profile(&self.shared, viewer),
            viewer_apps(&self.shared, viewer),
        );
        self.sub_navigation = sub_navigation?;
        self.timezone = timezone;
        self.profile = profile;
        self.apps = apps;
        ctx.set_viewer_profile(self.profile.clone());
        if self.shared.global_search {
            self.search = search::state(&self.shared, ctx, &self.navigation);
        }
        if let Some(source) = &self.shared.notifications {
            let limit = self.shared.deadlines.navigation;
            self.inbox = Inbox::mount(source.clone(), ctx, limit).await;
        }
        self.missing = false;
        self.forbidden_subtitle = None;
        let subscribed = ctx.subscribed_topics().len();
        let inner = self.inner.insert(context::scope_sync(
            &self.shared.defaults,
            &self.timezone,
            || (self.factory)(ctx, &self.shared.deadlines),
        )?);
        let mounted = context::scope_async(
            self.shared.defaults.clone(),
            self.timezone.clone(),
            inner.mount(ctx),
        )
        .await;
        if let Err(error) = mounted {
            if error.kind() != LiveErrorKind::NotFound {
                self.clear().await?;
                return Err(error);
            }
            inner.drop_component().await?;
            self.show_missing(ctx, &error);
        }
        self.inner_topics = ctx.subscribed_topics()[subscribed..].to_vec();
        // 内层组件先订阅：角标订阅同名 topic 时 `subscribe` 去重，内层的那份因此仍记在 `inner_topics` 里。
        self.badges = context::scope_async(
            self.shared.defaults.clone(),
            self.timezone.clone(),
            Badges::mount(&self.shared, ctx, &self.navigation, &self.language),
        )
        .await;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        let inner = self.inner.as_ref().and_then(|inner| inner.title());
        crate::page::format_document_title(inner.as_deref(), Some(&self.brand_name))
    }

    fn heading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.heading())
    }

    fn subheading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.subheading())
    }

    /// 通配 404 页与记录不存在页是整页结论：外壳照常，首屏状态码是真实的 404。
    fn status(&self) -> Option<u16> {
        if self.missing || self.catch_all {
            return Some(404);
        }
        self.inner.as_ref().and_then(|inner| inner.status())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        // 权限查询失败只拒绝本次事件并保留内层页面，明确拒绝才清空。
        // 纯字段更新只校验当前页准入，避免同一批次内 N 个 Update 重复重算整棵侧栏导航。
        if matches!(
            event.operation,
            crate::sdui::ComponentOperation::Update { .. }
        ) {
            if !self.allow_current_page(ctx.viewer()).await? {
                self.clear().await?;
                ctx.render_page();
                return Ok(());
            }
        } else {
            let Some(resolved) = self.resolve(ctx.viewer()).await? else {
                self.clear().await?;
                self.bump_shell_epoch();
                ctx.render_page();
                return Ok(());
            };
            if !self.navigation.same_structure(&resolved) {
                self.navigation = resolved;
                self.bump_shell_epoch();
            } else {
                self.navigation = resolved;
            }
        }
        if let Some(search) = &mut self.search
            && search.handle_event(&event, ctx.viewer()).await.is_applied()
        {
            self.bump_shell_epoch();
            return Ok(());
        }
        if let Some(inbox) = &mut self.inbox
            && inbox.event(&event, ctx).await
        {
            self.bump_shell_epoch();
            return Ok(());
        }
        if let Some(tz) = context::handle_timezone_event(&self.shared, &event, ctx.viewer()).await {
            self.timezone = tz;
            self.bump_shell_epoch();
            return Ok(());
        }
        self.dispatch_inner_event(event, ctx).await
    }

    /// 明确拒绝时清空内层并返回 forbidden，runtime 据此摘除本页，停止向它推送渲染。
    /// 空 topic 是内层页面 mount 期 `load_async` 的结果：取数在 mount 的授权之下发起，与在 mount 里取完同一回事，不逐条重跑导航裁决，一批结果因此不会把页锁占成「条数 × 裁决期限」。
    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        let (defaults, timezone) = (self.shared.defaults.clone(), self.timezone.clone());
        context::scope_async(defaults, timezone, self.route_info(message, ctx)).await
    }

    /// 内层页面的流统一加 `inner:` 前缀，避免与 `$fly-*` 外壳流冲突。
    fn streams(&self) -> Vec<StreamSpec> {
        let mut streams = context::scope_sync(&self.shared.defaults, &self.timezone, || {
            self.inner.as_ref().map(ComponentBox::streams)
        })
        .unwrap_or_default();
        for spec in &mut streams {
            spec.key = format!("{INNER_STREAM_PREFIX}{}", spec.key);
        }
        streams.extend(self.badges.as_ref().and_then(Badges::stream));
        streams
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        let (defaults, timezone) = (self.shared.defaults.clone(), self.timezone.clone());
        Box::pin(context::scope_async(
            defaults,
            timezone,
            self.route_stream(item, ctx),
        ))
        .await
    }

    async fn authorize_query(&mut self, viewer: &Viewer) -> LiveResult {
        let allowed = self.tenant_matches(viewer)
            && context::check_cluster_gate(&self.shared, self.cluster, viewer).await?
            && self
                .shared
                .access
                .allows(&self.shared.id, viewer, &self.path)
                .await
                .or_unavailable()?;
        if !allowed {
            self.clear().await?;
            return Err(self.denied());
        }
        match &mut self.inner {
            Some(inner) => inner.authorize_query(viewer).await,
            None => Err(self.denied()),
        }
    }

    /// 不写成 `async fn`：查询 future 只借内层组件，借整个外层页面会要求它可跨线程共享。
    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        ctx: &'a mut QueryCtx<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        let future: ComponentFuture<'a> = match &self.inner {
            Some(inner) => Box::pin(context::scope_async(
                self.shared.defaults.clone(),
                self.timezone.clone(),
                inner.query(event, ctx),
            )),
            None => {
                let denied = self.denied();
                Box::pin(async move { Err(denied) })
            }
        };
        future
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        crate::Lazy::new(move |sink| self.render_shell(ctx, sink))
    }

    fn schema_state(&self) -> Value {
        self.inner
            .as_ref()
            .map_or(Value::Null, |inner| inner.schema_state())
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = vec![crate::fly::ADMIN_STYLE];
        if let Some(inner) = &self.inner {
            styles.extend(inner.styles());
        }
        styles
    }

    fn scripts(&self) -> Vec<Script> {
        self.inner
            .as_ref()
            .map_or_else(Vec::new, |inner| inner.scripts())
    }

    fn head(&self) -> Vec<crate::HeadTag> {
        let mut head = Vec::new();
        if let Some(tag) = self
            .shared
            .theme
            .as_ref()
            .and_then(crate::page::PanelTheme::style_tag)
        {
            head.push(tag);
        }
        if let Some(inner) = &self.inner {
            head.extend(inner.head());
        }
        head
    }

    async fn drop_component(&mut self) -> LiveResult {
        self.clear().await
    }
}
