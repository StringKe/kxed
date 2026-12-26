//! `Panel::frontend_page` 与 `Panel::frontend_page_at` 注册入口：把 [`FrontendPage`] 接入 Panel 导航、
//! 权限可见性与外壳，正文用同源 iframe 加载应用提供的前端产物；`register` 时把静态、上下文与 Procedure 路由交给 host。

use super::access::record_decision_timeout;
use super::resource::tenant_admits;
use super::{Entry, Label, Panel, Shared, Visibility, cluster, routes};
use crate::fly::frontend::{
    FrontendAssets, FrontendCsp, FrontendCtx, FrontendPage, FrontendRequest, FrontendRoute,
    FrontendTheme,
};
use crate::fly::resource::feedback::failure_view;
use crate::fly::{ResourceError, ResourceErrorKind, ResourceRoutes, i18n};
use crate::sdui::{
    ComponentBox, ComponentFuture, Language, Lazy, LiveComponent, LiveError, LiveResult, MountCtx,
    MountReason, RenderCtx, RenderSsr, SchemaRender, Script, Style, Viewer,
};
use kxed_view::view;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

type AllowsFn =
    Arc<dyn Fn(Viewer) -> ComponentFuture<'static, Result<bool, ResourceError>> + Send + Sync>;
type ContextFn = Arc<
    dyn Fn(FrontendRequest) -> ComponentFuture<'static, Result<Value, ResourceError>> + Send + Sync,
>;

pub(super) struct PendingFrontend {
    pub(super) pattern: String,
    pub(super) invalid: Option<String>,
    pub(super) allows: AllowsFn,
    pub(super) context: ContextFn,
    pub(super) assets: FrontendAssets,
    pub(super) csp: FrontendCsp,
}

impl Panel {
    /// 按 [`FrontendPage::route`] 注册自定义前端页面，自动同步侧栏导航、图标、骨架屏与权限可见性。
    pub fn frontend_page<P, F>(self, factory: F) -> Self
    where
        P: FrontendPage,
        F: Fn() -> P + Send + Sync + 'static,
    {
        self.frontend_page_at(P::route(), factory)
    }

    /// 在显式路由路径下注册 [`FrontendPage`]（适合同一契约类型挂载到多个路径或带参数路径）。
    pub fn frontend_page_at<P, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        P: FrontendPage,
        F: Fn() -> P + Send + Sync + 'static,
    {
        let full_path = routes::join(&self.base, path.as_ref());
        let factory = Arc::new(factory);
        let probe = factory();
        let assets = probe.assets();
        let csp = probe.csp();
        let label = P::is_in_navigation().then(|| {
            let mut label = Label::new(|page| P::localized_label(page));
            label.icon = P::icon();
            label
        });
        let visible = P::is_in_navigation().then(|| {
            let source = factory.clone();
            let panel = self.shared.id.clone();
            let entry = full_path.clone();
            let visibility: Visibility = Arc::new(move |viewer: Viewer, limit: Duration| {
                let page = source();
                let (panel, entry) = (panel.clone(), entry.clone());
                let deadline = Instant::now() + limit;
                Box::pin(async move {
                    let Ok(decision) = timeout_at(deadline, page.allows(&viewer)).await else {
                        record_decision_timeout(&panel, &entry, limit);
                        return Ok(false);
                    };
                    match decision {
                        Ok(allowed) => Ok(allowed),
                        Err(error) if error.is_retryable() => Err(error.to_string()),
                        Err(_) => Ok(false),
                    }
                })
            });
            visibility
        });
        let allows: AllowsFn = {
            let factory = factory.clone();
            Arc::new(move |viewer: Viewer| {
                let factory = factory.clone();
                Box::pin(async move { factory().allows(&viewer).await })
            })
        };
        let context: ContextFn = {
            let factory = factory.clone();
            Arc::new(move |request: FrontendRequest| {
                let factory = factory.clone();
                Box::pin(async move {
                    let page = factory();
                    page.context(FrontendCtx {
                        viewer: &request.viewer,
                        params: &request.params,
                        query: request.query.as_deref(),
                        language: &request.language,
                    })
                    .await
                })
            })
        };
        let invalid = full_path
            .contains("{*")
            .then(|| "frontend page route cannot contain a wildcard segment".to_string());
        self.frontend.push(PendingFrontend {
            pattern: full_path.clone(),
            invalid,
            allows,
            context,
            assets,
            csp,
        });
        self.last_entry_start = Some(self.shared.entries.len());
        self.shared.entries.push(Entry {
            path: full_path,
            label,
            factory: Arc::new(move |_, _| Ok(ComponentBox::new(FrontendFrame::new(factory())))),
            visible,
            crumb: None,
            group: self.group,
            skeleton: P::skeleton(),
            cluster: None,
            cluster_root: None,
            has_inner_page: true,
            clear_on_forbidden_event: false,
            badge: None,
        });
        self
    }
}

pub(super) fn offer_routes(shared: &Arc<Shared>, pending: Vec<PendingFrontend>) {
    for item in pending {
        let panel = shared.id.clone();
        let source = shared.clone();
        let pattern = item.pattern.clone();
        let allows = item.allows;
        let authorize = Arc::new(move |viewer: Viewer, params: BTreeMap<String, String>| {
            let shared = source.clone();
            let pattern = pattern.clone();
            let allows = allows.clone();
            let future: ComponentFuture<'static, Result<String, ResourceError>> =
                Box::pin(async move { admit(&shared, &pattern, &allows, viewer, params).await });
            future
        });
        let route = FrontendRoute::new(
            item.pattern,
            authorize,
            item.context,
            item.assets,
            FrontendTheme::new(shared.theme.as_ref()),
            item.csp,
        );
        if !crate::fly::frontend::offer(route) {
            tracing::warn!(
                target: "kxed::livecell",
                panel = %panel,
                "frontend pages need the Panel registered inside FlyAccountPlugin::with_panels; this page's assets, context and procedure bridge are not mounted"
            );
        }
    }
}

async fn admit(
    shared: &Arc<Shared>,
    pattern: &str,
    allows: &AllowsFn,
    viewer: Viewer,
    params: BTreeMap<String, String>,
) -> Result<String, ResourceError> {
    if !tenant_admits(shared, &viewer, |name| params.get(name).map(String::as_str)) {
        return Err(denied());
    }
    if let Some(index) = shared
        .clusters
        .iter()
        .position(|meta| meta.items.iter().any(|item| item.path == pattern))
    {
        match cluster::allows(shared, index, &viewer).await {
            Ok(true) => {}
            Ok(false) => return Err(denied()),
            Err(_) => return Err(ResourceError::operation(ResourceErrorKind::Failed)),
        }
    }
    let bound = ResourceRoutes::new(pattern)
        .bind_with(|name| params.get(name).map(String::as_str))
        .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?
        .index();
    match shared.access.allows(&shared.id, &viewer, &bound).await {
        Ok(true) => {}
        Ok(false) => return Err(denied()),
        Err(_) => return Err(ResourceError::operation(ResourceErrorKind::Failed)),
    }
    match allows(viewer).await {
        Ok(true) => Ok(bound),
        Ok(false) => Err(denied()),
        Err(error) if error.is_retryable() => Err(error),
        Err(_) => Err(denied()),
    }
}

fn denied() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Denied, "fly-operation-denied")
}

struct FrontendFrame<P: FrontendPage> {
    page: P,
    error: Option<ResourceError>,
    location: String,
    language: Language,
    src: String,
}

impl<P: FrontendPage> FrontendFrame<P> {
    fn new(page: P) -> Self {
        Self {
            page,
            error: None,
            location: String::new(),
            language: Language::default(),
            src: String::new(),
        }
    }

    async fn check_access(&self, viewer: &Viewer) -> Result<(), ResourceError> {
        match self.page.allows(viewer).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(ResourceError::operation(ResourceErrorKind::Denied)),
            Err(error) => Err(error),
        }
    }
}

fn mount_outcome(ctx: &MountCtx<'_>, error: Option<&ResourceError>) -> LiveResult {
    let retained = matches!(ctx.reason(), MountReason::Remount | MountReason::Navigate);
    match error {
        Some(error) if retained && error.is_retryable() => Err(LiveError::from(error.clone())),
        _ => Ok(()),
    }
}

impl<P: FrontendPage> LiveComponent for FrontendFrame<P> {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        self.location = match ctx.query() {
            Some(query) if !query.is_empty() => format!("{}?{query}", ctx.path()),
            _ => ctx.path().to_string(),
        };
        let mut src = format!("{}/__frontend/", ctx.path().trim_end_matches('/'));
        if let Some(query) = ctx.query().filter(|query| !query.is_empty()) {
            src.push('?');
            src.push_str(query);
        }
        self.src = src;
        self.error = None;
        if let Err(error) = self.check_access(ctx.viewer()).await {
            self.error = Some(error);
        }
        mount_outcome(ctx, self.error.as_ref())
    }

    fn title(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
        }
        Some(P::document_title(&self.language))
    }

    fn heading(&self) -> Option<String> {
        if let Some(error) = &self.error {
            return Some(i18n::text(&self.language, error.status_heading(), &[]));
        }
        Some(P::heading(&self.language))
    }

    fn subheading(&self) -> Option<String> {
        if self.error.is_some() {
            return None;
        }
        P::subheading(&self.language)
    }

    fn status(&self) -> Option<u16> {
        self.error.as_ref().and_then(ResourceError::page_status)
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        Lazy::new(move |sink| {
            if let Some(error) = &self.error {
                let err_ctx = match ctx.hook_runtime() {
                    Some(rt) => ctx.with_hook_ambient(
                        rt.ambient()
                            .with_status_code(error.page_status())
                            .with_inner_page(true),
                    ),
                    None => ctx,
                };
                let title = i18n::text(&err_ctx, error.status_heading(), &[]);
                let page = crate::sdui::ResourcePage::make(title.clone()).title(title);
                let view = failure_view(error, None, self.location.clone(), true);
                sink.render(page.render_outcome(err_ctx, err_ctx.render(view)));
                return;
            }
            let heading = P::heading(&ctx);
            if P::is_full_screen() {
                sink.render(view! {
                    <iframe class="kxed-frontend-frame" data-kxed-full-screen="true" src={self.src.clone()} title={heading.clone()}></iframe>
                });
                return;
            }
            let mut page =
                crate::sdui::ResourcePage::make(heading.clone()).title(P::document_title(&ctx));
            if let Some(subheading) = P::subheading(&ctx) {
                page = page.subheading(subheading);
            }
            let body = view! {
                <iframe class="kxed-frontend-frame" src={self.src.clone()} title={heading.clone()}></iframe>
            };
            sink.render(page.render(ctx, body));
        })
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles = crate::sdui::ResourcePage::styles();
        styles.push(crate::sdui::style!(file: "assets/frontend-page.css"));
        styles
    }

    fn scripts(&self) -> Vec<Script> {
        Vec::new()
    }
}
