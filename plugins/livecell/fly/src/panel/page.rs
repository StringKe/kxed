use super::{navigation, Crumb, Factory, Shared, TopbarCtx};
use kxed_livecell_sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_sdui::{
    Breadcrumb, ComponentBox, ComponentEvent, ComponentFuture, EventCtx, Html, Language,
    LiveComponent, LiveError, LiveResult, LiveResultExt, MountCtx, Navigation, OfflineNotice,
    PanelLayout, QueryCtx, RenderCtx, ResolvedNavigation, ResultView, SchemaRender, Script, Style,
    TopicMessage, Viewer, ViewerProfile, WarnWindow,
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
}

impl PanelPage {
    pub(super) fn new(shared: Arc<Shared>, factory: Factory, crumb: Option<Crumb>) -> Self {
        Self {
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
        }
    }

    fn denied(&self) -> LiveError {
        LiveError::forbidden(crate::i18n::text(&self.language, ACCESS_DENIED, &[]))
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

    /// 详情、编辑与新建页不在侧栏里，只借所属列表的条目激活。面包屑补上当前页标题，
    /// 所属列表那一段因此成为可点的返回路径。
    fn nested_heading(&self) -> Option<String> {
        let trail = self.navigation.active_trail();
        let owner = trail.last()?;
        if owner.url_path().trim_end_matches('/') == self.path.trim_end_matches('/') {
            return None;
        }
        self.inner.as_ref().and_then(|inner| inner.heading())
    }

    /// 本页 `return_to` 记着的所属列表地址，面包屑的列表段据此带回列表原来的筛选、排序与分页。
    fn list_return(&self) -> Option<String> {
        let trail = self.navigation.active_trail();
        let owner = trail.last()?.url_path();
        let (_, query) = self.return_to.split_once('?')?;
        crate::resource::return_to_list(query, owner)
    }

    async fn clear(&mut self) -> LiveResult {
        self.navigation = ResolvedNavigation::default();
        let Some(inner) = &mut self.inner else {
            return Ok(());
        };
        // 释放完成后才摘掉内层：中途取消时外层回到待释放队列，重试仍能释放内层。
        let released = inner.drop_component().await;
        self.inner = None;
        released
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
        // 资料只用于显示，取不到时空资料照常出页，不为它把整页变成 503。
        self.profile = match self.shared.access.profile(ctx.viewer()).await {
            Ok(profile) => profile,
            Err(error) => {
                if let Some(suppressed) = PROFILE_FAILURES.admit() {
                    tracing::warn!(
                        target: "kxed::livecell",
                        panel = %self.shared.id,
                        %error,
                        suppressed,
                        "Fly panel viewer profile unavailable, rendering an empty profile"
                    );
                }
                ViewerProfile::default()
            }
        };
        ctx.set_viewer_profile(self.profile.clone());
        let inner = self
            .inner
            .insert((self.factory)(ctx, &self.shared.deadlines)?);
        if let Err(error) = inner.mount(ctx).await {
            self.clear().await?;
            return Err(error);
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

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        // 权限查询失败只拒绝本次事件并保留内层页面，明确拒绝才清空。
        let Some(resolved) = self.resolve(ctx.viewer()).await? else {
            self.clear().await?;
            ctx.render_page();
            return Ok(());
        };
        self.navigation = resolved;
        match &mut self.inner {
            Some(inner) => inner.event(event, ctx).await,
            None => Ok(()),
        }
    }

    /// 明确拒绝时清空内层并返回 forbidden，runtime 据此摘除本页，不再向它推送渲染。
    /// 空 topic 是内层页面 mount 期 `load_async` 的结果：取数在 mount 的授权之下发起，与在 mount 里取完同一回事，
    /// 不再逐条重跑导航裁决，一批结果因此不会把页锁占成「条数 × 裁决期限」。
    async fn info(&mut self, message: &TopicMessage, ctx: &mut EventCtx<'_>) -> LiveResult {
        if !message.topic.is_empty() {
            let Some(resolved) = self.resolve(ctx.viewer()).await? else {
                self.clear().await?;
                return Err(self.denied());
            };
            self.navigation = resolved;
        }
        match &mut self.inner {
            Some(inner) => inner.info(message, ctx).await,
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
        let ctx = ctx.with_viewer_profile(&self.profile);
        let content = self.inner.as_ref().map_or_else(
            || ctx.render(ResultView::forbidden().subtitle(crate::i18n::msg(ACCESS_DENIED))),
            |inner| inner.render(ctx),
        );
        let mut breadcrumb = Breadcrumb::from_navigation(&self.navigation);
        if let Some(current) = self.nested_heading() {
            if let (Some(list), Some(owner)) = (self.list_return(), breadcrumb.len().checked_sub(1))
            {
                breadcrumb = breadcrumb.link_at(owner, list);
            }
            if let Some((label, url)) = &self.middle {
                breadcrumb = breadcrumb.item(label.clone(), url.clone());
            }
            breadcrumb = breadcrumb.text(current);
        }
        let topbar = ctx.viewer().map(|viewer| TopbarCtx {
            viewer,
            profile: &self.profile,
            return_to: &self.return_to,
            links: self.shared.account_links.as_ref(),
        });
        let content = match topbar
            .as_ref()
            .and_then(|topbar| topbar.impersonation_banner(&ctx))
        {
            Some(banner) => HtmlDiv::new().child(banner).child(content).to_html(),
            None => content,
        };
        let mut layout = PanelLayout::make()
            .brand(self.shared.brand.clone())
            .navigation(self.navigation.clone())
            .wide()
            .child(content);
        if breadcrumb.len() > 1 {
            layout = layout.breadcrumb(breadcrumb);
        }
        if let Some(topbar) = topbar {
            for item in &self.shared.topbar_items {
                layout = layout.topbar_end(item(&ctx, &topbar));
            }
            if self.shared.account_menu {
                for slot in topbar.account_menu(&ctx) {
                    layout = layout.topbar_end(slot);
                }
            }
        }
        HtmlDiv::new()
            .class("kxed-fly")
            .child(ctx.render(OfflineNotice::make()))
            .child(ctx.render(layout))
            .to_html()
    }

    fn schema_state(&self) -> Value {
        self.inner
            .as_ref()
            .map_or(Value::Null, |inner| inner.schema_state())
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = vec![crate::ADMIN_STYLE];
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
