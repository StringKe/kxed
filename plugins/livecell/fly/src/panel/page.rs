use super::{navigation, Factory, Shared};
use kxed_livecell_sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_sdui::{
    Breadcrumb, ComponentBox, ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent,
    LiveError, LiveResult, LiveResultExt, Locale, MountContext, Navigation, PanelLayout,
    QueryContext, RenderContext, ResolvedNavigation, ResultView, SchemaRender, Script, Style,
    TopicMessage, Viewer,
};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

const ACCESS_DENIED: &str = "fly-panel-denied";

pub(super) struct PanelPage {
    shared: Arc<Shared>,
    factory: Factory,
    inner: Option<ComponentBox>,
    path: String,
    tenant: Option<String>,
    entries: Navigation,
    navigation: ResolvedNavigation,
    locale: Locale,
}

impl PanelPage {
    pub(super) fn new(shared: Arc<Shared>, factory: Factory) -> Self {
        Self {
            shared,
            factory,
            inner: None,
            path: String::new(),
            tenant: None,
            entries: Navigation::new(),
            navigation: ResolvedNavigation::default(),
            locale: Locale::en(),
        }
    }

    fn denied(&self) -> LiveError {
        LiveError::forbidden(crate::i18n::text(&self.locale, ACCESS_DENIED, &[]))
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
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        self.path = context.path().to_string();
        self.locale = context.locale().clone();
        self.tenant = self
            .shared
            .tenant_parameter
            .as_ref()
            .and_then(|name| context.param(name))
            .map(str::to_string);
        if !self.tenant_matches(context.viewer()) {
            return Err(self.denied());
        }
        self.entries = navigation::bind(&self.shared, context);
        // 权限查询失败是账户存储或业务依赖的暂时故障，不是页面缺陷：host 据此回可重试的 503。
        let Some(resolved) =
            navigation::authorize(&self.shared, &self.entries, context.viewer(), &self.path)
                .await
                .or_unavailable()?
        else {
            return Err(self.denied());
        };
        self.navigation = resolved;
        let inner = self.inner.insert((self.factory)(context)?);
        if let Err(error) = inner.mount(context).await {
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

    async fn event(&mut self, event: ComponentEvent, context: &mut EventContext<'_>) -> LiveResult {
        // 权限查询失败只拒绝本次事件并保留内层页面，明确拒绝才清空。
        let Some(resolved) = self.resolve(context.viewer()).await? else {
            self.clear().await?;
            context.render_page();
            return Ok(());
        };
        self.navigation = resolved;
        match &mut self.inner {
            Some(inner) => inner.event(event, context).await,
            None => Ok(()),
        }
    }

    /// 明确拒绝时清空内层并返回 forbidden，runtime 据此摘除本页，不再向它推送渲染。
    async fn info(&mut self, message: &TopicMessage, context: &mut EventContext<'_>) -> LiveResult {
        let Some(resolved) = self.resolve(context.viewer()).await? else {
            self.clear().await?;
            return Err(self.denied());
        };
        self.navigation = resolved;
        match &mut self.inner {
            Some(inner) => inner.info(message, context).await,
            None => {
                context.skip_render();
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
        context: &'a mut QueryContext<'_>,
    ) -> impl Future<Output = LiveResult> + Send {
        let future: ComponentFuture<'a> = match &self.inner {
            Some(inner) => inner.query(event, context),
            None => {
                let denied = self.denied();
                Box::pin(async move { Err(denied) })
            }
        };
        future
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let content = self.inner.as_ref().map_or_else(
            || context.render(ResultView::forbidden().subtitle(crate::i18n::msg(ACCESS_DENIED))),
            |inner| inner.render(context),
        );
        let mut breadcrumb = Breadcrumb::from_navigation(&self.navigation);
        if let Some(current) = self.nested_heading() {
            breadcrumb = breadcrumb.text(current);
        }
        let mut layout = PanelLayout::make()
            .brand(self.shared.brand.clone())
            .navigation(self.navigation.clone())
            .wide()
            .child(content);
        if breadcrumb.len() > 1 {
            layout = layout.breadcrumb(breadcrumb);
        }
        if let (Some(tools), Some(viewer)) = (&self.shared.tools, context.viewer()) {
            layout = layout.topbar_end(tools(viewer));
        }
        HtmlDiv::new()
            .class("kxed-fly")
            .child(context.render(layout))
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
