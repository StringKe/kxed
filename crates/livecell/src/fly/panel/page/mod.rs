mod render;

pub(in crate::fly::panel) use render::Shell;

use super::notifications::Inbox;
use super::{navigation, not_found, search, Crumb, Factory, Shared};
use crate::sdui::{
    ComponentBox, ComponentEvent, ComponentFuture, EventCtx, GlobalSearchState, Html, Language,
    LiveComponent, LiveError, LiveErrorKind, LiveResult, LiveResultExt, MountCtx, Navigation,
    QueryCtx, RenderCtx, ResolvedNavigation, Script, StreamItem, StreamSpec, Style, TopicMessage,
    Viewer, ViewerProfile, WarnWindow,
};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, LazyLock};

const ACCESS_DENIED: &str = "fly-panel-denied";

/// 资料来源故障时每次 mount 都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static PROFILE_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

pub(super) struct PanelPage {
    shared: Arc<Shared>,
    factory: Factory,
    crumb: Option<Crumb>,
    /// mount 时按 `crumb` 算出的中间一段，例如从详情进入编辑时的详情。
    middle: Option<(String, String)>,
    inner: Option<ComponentBox>,
    path: String,
    /// 带查询串的本页地址，账户菜单的确认页据此返回原页。
    return_to: String,
    tenant: Option<String>,
    entries: Navigation,
    navigation: ResolvedNavigation,
    /// 授权与查询入口没有 ctx，拒绝文案按 mount 存下的语言取。
    language: Language,
    profile: ViewerProfile,
    /// `Panel::with_global_search` 开启时顶栏搜索框的状态。
    search: Option<GlobalSearchState>,
    /// `Panel::database_notifications` 开启且 viewer 已登录时的通知中心。
    inbox: Option<Inbox>,
    /// 内层页面报了记录不存在，主体是面板内的结果页，多标签页栏不收录它。
    missing: bool,
    catch_all: bool,
}

impl PanelPage {
    /// `catch_all` 是 Panel 的兜底 404 页，与记录不存在页一样不进多标签页栏。
    pub(super) fn new(
        shared: Arc<Shared>,
        factory: Factory,
        crumb: Option<Crumb>,
        catch_all: bool,
    ) -> Self {
        Self {
            catch_all,
            shared,
            factory,
            crumb,
            middle: None,
            inner: None,
            path: String::new(),
            return_to: String::new(),
            tenant: None,
            entries: Navigation::new(),
            navigation: ResolvedNavigation::default(),
            language: Language::default(),
            profile: ViewerProfile::default(),
            search: None,
            inbox: None,
            missing: false,
        }
    }

    fn denied(&self) -> LiveError {
        LiveError::forbidden(crate::fly::i18n::text(&self.language, ACCESS_DENIED, &[]))
    }

    /// 只借字段：内层 `ComponentBox` 不是 `Sync`，借整个页面的 future 不能跨线程。
    fn resolve<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> impl Future<Output = LiveResult<Option<ResolvedNavigation>>> + Send + 'a {
        let allowed = self.tenant_matches(viewer);
        let (shared, entries, path) = (&self.shared, &self.entries, &self.path);
        async move {
            if !allowed {
                return Ok(None);
            }
            navigation::authorize(shared, entries, viewer, path)
                .await
                .or_unavailable()
        }
    }

    fn tenant_matches(&self, viewer: &Viewer) -> bool {
        self.shared.tenant_parameter.is_none()
            || self
                .tenant
                .as_deref()
                .is_some_and(|tenant| viewer.tenant() == Some(tenant))
    }

    /// 内层页面 mount 报 `NotFound`（记录不存在）：外壳、导航与权限结论保留，主体换成面板内的「记录不存在」结果页，不让这类错误掉出后台变成站点根的 404。
    fn show_missing(&mut self, ctx: &MountCtx<'_>, error: &LiveError) {
        let trail = self.navigation.active_trail();
        let missing = not_found::Missing::new(&self.shared, ctx, trail.last().copied(), error);
        self.inner = Some(ComponentBox::new(missing));
        self.missing = true;
    }

    async fn clear(&mut self) -> LiveResult {
        self.navigation = ResolvedNavigation::default();
        self.search = None;
        self.inbox = None;
        self.missing = false;
        let Some(inner) = &mut self.inner else {
            return Ok(());
        };
        // 释放完成后才摘掉内层：中途取消时外层回到待释放队列，重试仍能释放内层。
        let released = inner.drop_component().await;
        self.inner = None;
        released
    }
}

/// 资料只用于显示，取不到时空资料照常出页，不为它把整页变成 503。
pub(in crate::fly::panel) async fn viewer_profile(
    shared: &Shared,
    viewer: &Viewer,
) -> ViewerProfile {
    match shared.access.profile(viewer).await {
        Ok(profile) => profile,
        Err(error) => {
            if let Some(suppressed) = PROFILE_FAILURES.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    panel = %shared.id,
                    %error,
                    suppressed,
                    "Fly panel viewer profile unavailable, rendering an empty profile"
                );
            }
            ViewerProfile::default()
        }
    }
}

impl LiveComponent for PanelPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.path = ctx.path().to_string();
        self.return_to = match ctx.query() {
            Some(query) if !query.is_empty() => format!("{}?{query}", self.path),
            _ => self.path.clone(),
        };
        self.language = ctx.language();
        self.middle = self.crumb.as_ref().and_then(|crumb| crumb(ctx));
        self.tenant = self
            .shared
            .tenant_parameter
            .as_ref()
            .and_then(|name| ctx.param(name))
            .map(str::to_string);
        if !self.tenant_matches(ctx.viewer()) {
            return Err(self.denied());
        }
        self.entries = navigation::bind(&self.shared, ctx);
        // 权限查询失败是账户存储或业务依赖的暂时故障，不是页面缺陷：host 据此回可重试的 503。
        let Some(resolved) =
            navigation::authorize(&self.shared, &self.entries, ctx.viewer(), &self.path)
                .await
                .or_unavailable()?
        else {
            return Err(self.denied());
        };
        self.navigation = resolved;
        self.profile = viewer_profile(&self.shared, ctx.viewer()).await;
        ctx.set_viewer_profile(self.profile.clone());
        if self.shared.global_search {
            self.search = search::state(&self.shared, ctx, &self.navigation);
        }
        if let Some(source) = &self.shared.notifications {
            let limit = self.shared.deadlines.navigation;
            self.inbox = Inbox::mount(source.clone(), ctx, limit).await;
        }
        self.missing = false;
        let inner = self
            .inner
            .insert((self.factory)(ctx, &self.shared.deadlines)?);
        if let Err(error) = inner.mount(ctx).await {
            if error.kind() != LiveErrorKind::NotFound {
                self.clear().await?;
                return Err(error);
            }
            inner.drop_component().await?;
            self.show_missing(ctx, &error);
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.title())
    }

    fn heading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.heading())
    }

    fn subheading(&self) -> Option<String> {
        self.inner.as_ref().and_then(|inner| inner.subheading())
    }

    /// 兜底 404 页与记录不存在页是整页结论：外壳照常，首屏状态码是真实的 404。
    fn status(&self) -> Option<u16> {
        if self.missing || self.catch_all {
            return Some(404);
        }
        self.inner.as_ref().and_then(|inner| inner.status())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        // 权限查询失败只拒绝本次事件并保留内层页面，明确拒绝才清空。
        let Some(resolved) = self.resolve(ctx.viewer()).await? else {
            self.clear().await?;
            ctx.render_page();
            return Ok(());
        };
        self.navigation = resolved;
        if let Some(search) = &mut self.search {
            if search.handle_event(&event, ctx.viewer()).await.is_applied() {
                return Ok(());
            }
        }
        if let Some(inbox) = &mut self.inbox {
            if inbox.event(&event, ctx).await {
                return Ok(());
            }
        }
        match &mut self.inner {
            Some(inner) => inner.event(event, ctx).await,
            None => Ok(()),
        }
    }

    /// 明确拒绝时清空内层并返回 forbidden，runtime 据此摘除本页，停止向它推送渲染。
    /// 空 topic 是内层页面 mount 期 `load_async` 的结果：取数在 mount 的授权之下发起，与在 mount 里取完同一回事，不逐条重跑导航裁决，一批结果因此不会把页锁占成「条数 × 裁决期限」。
    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        if !message.topic.is_empty() {
            let Some(resolved) = self.resolve(ctx.viewer()).await? else {
                self.clear().await?;
                return Err(self.denied());
            };
            self.navigation = resolved;
            if let Some(inbox) = &mut self.inbox {
                if inbox.info(message, ctx.viewer()).await {
                    return Ok(());
                }
            }
        }
        match &mut self.inner {
            Some(inner) => inner.info(message, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    /// 内层页面的流：procedure 流在流期间由 core 复查授权，不再逐项重跑导航裁决。
    fn streams(&self) -> Vec<StreamSpec> {
        self.inner
            .as_ref()
            .map(ComponentBox::streams)
            .unwrap_or_default()
    }

    async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        match &mut self.inner {
            Some(inner) => inner.on_stream(item, ctx).await,
            None => {
                ctx.skip_render();
                Ok(())
            }
        }
    }

    async fn authorize_query(&mut self, viewer: &Viewer) -> LiveResult {
        let allowed = self.tenant_matches(viewer)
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
            Some(inner) => inner.query(event, ctx),
            None => {
                let denied = self.denied();
                Box::pin(async move { Err(denied) })
            }
        };
        future
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        self.render_shell(ctx)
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

    async fn drop_component(&mut self) -> LiveResult {
        self.clear().await
    }
}
