//! 原生 HTTP 页面（导入页、导入结果页、登录后账户中心）复用 Panel 静态外壳：准入与侧栏导航同一次裁决，没有 Livecell 连接，因此不带全局搜索、通知中心与断线提示；
//! 配合 `Layout::static_document` 加载主题脚本、runtime 与 Alpine，账户菜单、侧栏折叠、租户切换与配色切换照常可用。

use super::hook_runtime::{matches_panel_path, panel_layout_kind, with_frame_ctx};
use super::page::{
    host_topbar_end_items, resolve_app_launcher_url, viewer_apps, viewer_profile,
    wrap_impersonation_banner, Shell,
};
use super::resource::tenant_admits;
use super::{navigation, AppLink, PanelTheme, Shared, TopbarCtx};
use crate::hooks::{HookLayoutKind, RenderHookRegistry};
use crate::sdui::panel::{AppLayout, SubNavigation};
use crate::sdui::{
    render_with_assets, Brand, Breadcrumb, ComponentFuture, HeadTag, Language, RenderSink,
    RenderSsr, ResolvedNavigation, SchemaRender, Viewer, ViewerProfile,
};
use crate::LivecellRuntime;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Panel 交给原生 HTTP 页面的静态外壳入口：`Ok(None)` 是拒绝，`Err` 是暂时不可用。
pub type PanelFramer = Arc<
    dyn Fn(FrameVisit) -> ComponentFuture<'static, Result<Option<PanelFrame>, String>>
        + Send
        + Sync,
>;

/// 宿主 Panel 注册时上报的壳层句柄，供账户中心等原生页面自动继承宿主 `Brand` 与完整 `PanelLayout`。
#[derive(Clone)]
pub struct PanelShellHandle {
    pub id: String,
    pub base: String,
    pub tenant_parameter: Option<String>,
    pub brand: Brand,
    pub framer: PanelFramer,
    theme: Option<PanelTheme>,
    render_hooks: Arc<RenderHookRegistry>,
}

impl PanelShellHandle {
    /// 宿主 Panel 声明的主题配置（若存在）。
    pub fn theme(&self) -> Option<&PanelTheme> {
        self.theme.as_ref()
    }

    /// 宿主 Panel 共享的统一渲染钩子注册表，可传给 `DocumentLayout::with_render_hooks`。
    pub fn render_hooks(&self) -> &Arc<RenderHookRegistry> {
        &self.render_hooks
    }
    /// 按给定 `viewer` 的租户构造路由参数表（多租户 Panel 需要 `viewer.tenant()` 存在）。
    pub fn bound_params(&self, viewer: &Viewer) -> Option<BTreeMap<String, String>> {
        let mut params = BTreeMap::new();
        if let Some(param) = &self.tenant_parameter {
            let tenant = viewer.tenant()?;
            params.insert(param.clone(), tenant.to_owned());
        }
        Some(params)
    }

    /// 绑定租户占位符后的 Panel 根路径。
    pub fn bound_base(&self, viewer: &Viewer) -> String {
        match (&self.tenant_parameter, viewer.tenant()) {
            (Some(param), Some(tenant)) => self.base.replace(&format!("{{{param}}}"), tenant),
            _ => self.base.clone(),
        }
    }

    /// 判断站内路径是否落在本 Panel 前缀下（支持 `{tenant}` 占位段）。
    pub fn matches_path(&self, path: &str) -> bool {
        matches_panel_path(&self.base, path)
    }
}

thread_local! {
    static OFFERED_SHELLS: RefCell<Option<Vec<PanelShellHandle>>> = const { RefCell::new(None) };
}

/// 在 `register` 期间同步收集 `Panel::register` 上报的宿主 Panel 壳层句柄。
pub fn collect_shells<T>(register: impl FnOnce() -> T) -> (T, Vec<PanelShellHandle>) {
    let outer = OFFERED_SHELLS.with(|slot| slot.borrow_mut().replace(Vec::new()));
    let result = register();
    let shells = OFFERED_SHELLS.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), outer));
    (result, shells.unwrap_or_default())
}

pub(super) fn offer_shell(shared: &Arc<Shared>, runtime: &LivecellRuntime) {
    OFFERED_SHELLS.with(|slot| {
        if let Some(shells) = slot.borrow_mut().as_mut() {
            shells.push(PanelShellHandle {
                id: shared.id.clone(),
                base: shared.base.clone(),
                tenant_parameter: shared.tenant_parameter.clone(),
                brand: shared.brand.clone(),
                framer: framer(shared.clone(), runtime.clone()),
                theme: shared.theme.clone(),
                render_hooks: shared.render_hooks.clone(),
            });
        }
    });
}

/// 一次访问的事实：`active_path` 为 `Some(list)` 时按列表地址做准入并高亮侧栏对应项；
/// 为 `None` 时（例如账户中心）按绑定后的 Panel 根路径做准入裁决，不点亮任何业务 Resource 侧栏项。
pub struct FrameVisit {
    pub viewer: Viewer,
    pub active_path: Option<String>,
    pub params: BTreeMap<String, String>,
    pub language: Language,
    pub return_to: String,
}

/// `PanelFrame` 渲染产出的外壳视图：携带 HTML 字符串与全部去重 CSS/JS 资产，实现 [`RenderSsr`] 以便直通 `Layout::static_document` 且零资产丢失。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelFrameView {
    html: String,
    assets: kxed_view::Assets,
}

impl PanelFrameView {
    pub fn new(html: String, assets: kxed_view::Assets) -> Self {
        Self { html, assets }
    }

    pub fn as_str(&self) -> &str {
        &self.html
    }

    pub fn into_string(self) -> String {
        self.html
    }

    pub fn assets(&self) -> &kxed_view::Assets {
        &self.assets
    }
}

impl RenderSsr for PanelFrameView {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(&self.html);
        for asset in self.assets.items() {
            sink.push_asset(asset.clone());
        }
    }
}

pub struct PanelFrame {
    shared: Arc<Shared>,
    viewer: Viewer,
    navigation: ResolvedNavigation,
    profile: ViewerProfile,
    apps: Vec<AppLink>,
    return_to: String,
    api_tokens_url: Option<String>,
    head: Arc<[HeadTag]>,
}

pub(super) fn framer(shared: Arc<Shared>, runtime: LivecellRuntime) -> PanelFramer {
    Arc::new(move |visit: FrameVisit| {
        let shared = shared.clone();
        let runtime = runtime.clone();
        Box::pin(async move {
            let param = |name: &str| visit.params.get(name).map(String::as_str);
            if !tenant_admits(&shared, &visit.viewer, param) {
                return Ok(None);
            }
            let entries = navigation::bind_with(&shared, &visit.language, param);
            let (access_path, active_path) = match visit.active_path.as_deref() {
                Some(path) => (path.to_owned(), path),
                None => {
                    let bound = match &shared.tenant_parameter {
                        Some(name) => match param(name) {
                            Some(tenant) => shared.base.replace(&format!("{{{name}}}"), tenant),
                            None => return Ok(None),
                        },
                        None => shared.base.clone(),
                    };
                    (bound, "")
                }
            };
            let Some(navigation) = runtime
                .within_procedures(
                    &visit.viewer,
                    navigation::authorize_for(
                        &shared,
                        &entries,
                        &visit.viewer,
                        &access_path,
                        active_path,
                    ),
                )
                .await?
            else {
                return Ok(None);
            };
            let (profile, apps) = futures_util::join!(
                viewer_profile(&shared, &visit.viewer),
                viewer_apps(&shared, &visit.viewer),
            );
            let api_tokens_url = shared
                .api_tokens
                .as_ref()
                .and_then(|config| config.bound_url(param));
            let mut head = Vec::new();
            if let Some(tag) = shared.theme.as_ref().and_then(PanelTheme::style_tag) {
                head.push(tag);
            }
            Ok(Some(PanelFrame {
                shared,
                viewer: visit.viewer,
                navigation,
                profile,
                apps,
                return_to: visit.return_to,
                api_tokens_url,
                head: Arc::from(head),
            }))
        })
    })
}

impl PanelFrame {
    pub(crate) fn with_head(mut self, head: Arc<[HeadTag]>) -> Self {
        self.head = head;
        self
    }

    pub(crate) fn head(&self) -> &[HeadTag] {
        &self.head
    }

    /// 面包屑是所属列表加本页标题，标题同时是页头。
    pub fn render(
        &self,
        language: &Language,
        heading: &str,
        content: impl RenderSsr,
    ) -> PanelFrameView {
        self.render_with_sub_navigation(language, Some(heading), None, content)
    }

    /// 直接把带外壳的页面写入 `sink`。
    pub fn render_to(
        &self,
        language: &Language,
        heading: &str,
        content: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        self.render_with_sub_navigation_to(language, Some(heading), None, content, sink);
    }

    /// 支持传入 `SubNavigation` 的静态外壳渲染（供登录后 `/account/*` 子页与导入页共用同一 `PanelLayout`）。
    pub fn render_with_sub_navigation(
        &self,
        language: &Language,
        heading: Option<&str>,
        sub_navigation: Option<&SubNavigation>,
        content: impl RenderSsr,
    ) -> PanelFrameView {
        let (html, assets) = render_with_assets(|sink| {
            self.render_with_sub_navigation_to(language, heading, sub_navigation, content, sink);
        });
        PanelFrameView::new(html, assets)
    }

    /// 支持传入 `SubNavigation` 的静态外壳直写渲染。
    pub fn render_with_sub_navigation_to(
        &self,
        language: &Language,
        heading: Option<&str>,
        sub_navigation: Option<&SubNavigation>,
        content: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let timezone = super::ViewerTimezone::new(self.shared.defaults.current_timezone())
            .unwrap_or_else(|_| super::ViewerTimezone::utc());
        let mut breadcrumb = Breadcrumb::from_navigation(&self.navigation);
        if let Some(title) = heading {
            if !breadcrumb.is_empty() {
                breadcrumb = breadcrumb.text(title.to_owned());
            }
        }
        with_frame_ctx(
            "kxed-fly-frame",
            language,
            &self.viewer,
            &self.profile,
            &self.shared,
            panel_layout_kind(self.shared.layout.mode()),
            &self.return_to,
            timezone.as_str(),
            |ctx| {
                Shell {
                    shared: &self.shared,
                    navigation: &self.navigation,
                    sub_navigation,
                    profile: &self.profile,
                    apps: &self.apps,
                    timezone: &timezone,
                    return_to: &self.return_to,
                    api_tokens_url: self.api_tokens_url.as_deref(),
                    breadcrumb,
                    heading: heading.map(str::to_owned),
                    tab_title: None,
                    tracked: true,
                    live: None,
                }
                .render(ctx, content, sink);
            },
        );
    }

    /// 以 `AppLayout` 渲染无左侧业务侧栏的应用页（供 `/account/*` 个人账号中心等独立页使用）：
    /// 继承宿主 Panel 的 Brand、时区切换、语言切换、用户菜单、暗色切换与模拟横幅，但不渲染左侧业务侧栏与汉堡折叠按钮。
    pub fn render_app_page(
        &self,
        language: &Language,
        heading: Option<&str>,
        sub_navigation: Option<&SubNavigation>,
        back: Option<(&str, &str)>,
        requested_timezone: Option<&str>,
        content: impl RenderSsr,
    ) -> PanelFrameView {
        let (html, assets) = render_with_assets(|sink| {
            self.render_app_page_to(
                language,
                heading,
                sub_navigation,
                back,
                requested_timezone,
                content,
                sink,
            );
        });
        PanelFrameView::new(html, assets)
    }

    /// 以 `AppLayout` 直写无左侧业务侧栏的应用页到 `sink`。
    #[allow(clippy::too_many_arguments)]
    pub fn render_app_page_to(
        &self,
        language: &Language,
        heading: Option<&str>,
        sub_navigation: Option<&SubNavigation>,
        back: Option<(&str, &str)>,
        requested_timezone: Option<&str>,
        content: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let timezone = requested_timezone
            .and_then(|tz| super::ViewerTimezone::new(tz).ok())
            .or_else(|| super::ViewerTimezone::new(self.shared.defaults.current_timezone()).ok())
            .unwrap_or_else(super::ViewerTimezone::utc);
        with_frame_ctx(
            "kxed-fly-app-frame",
            language,
            &self.viewer,
            &self.profile,
            &self.shared,
            HookLayoutKind::App,
            &self.return_to,
            timezone.as_str(),
            |ctx| {
                let topbar = TopbarCtx {
                    viewer: &self.viewer,
                    profile: &self.profile,
                    return_to: &self.return_to,
                    links: self.shared.account_links.as_ref(),
                    api_tokens_url: self.api_tokens_url.as_deref(),
                    defaults: &self.shared.defaults,
                    timezone: &timezone,
                    access: &*self.shared.access,
                };
                let content = wrap_impersonation_banner(ctx, Some(&topbar), content);
                let base_path = match (&self.shared.tenant_parameter, self.viewer.tenant()) {
                    (Some(param), Some(tenant)) => {
                        self.shared.base.replace(&format!("{{{param}}}"), tenant)
                    }
                    _ => self.shared.base.clone(),
                };
                let mut layout = AppLayout::make()
                    .brand(self.shared.brand.clone())
                    .child(content);
                if !self.shared.theme_switch {
                    layout = layout.without_theme_switch();
                }
                if !base_path.contains('{') {
                    layout = layout.base_path(base_path);
                }
                if let Some((label, href)) = back {
                    layout = layout.back_link(label.to_owned(), href.to_owned());
                }
                if let Some(launcher_url) = self
                    .shared
                    .effective_app_launcher_url()
                    .and_then(|raw| resolve_app_launcher_url(&raw, Some(&self.viewer)))
                {
                    layout = layout.app_launcher(
                        launcher_url,
                        crate::fly::i18n::text(ctx, "fly-app-launcher", &[]),
                    );
                }
                if let Some(sub_navigation) = sub_navigation {
                    layout = layout.sub_navigation(sub_navigation.clone());
                }
                if let Some(heading) = heading {
                    layout = layout.heading(heading.to_owned());
                }
                for item in host_topbar_end_items(&self.shared, ctx, &topbar, true) {
                    layout = layout.topbar_end(item);
                }
                let layout = RefCell::new(Some(layout));
                sink.render(kxed_view::view! {
                    <div class="kxed-fly">
                        {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                            if let Some(layout) = layout.borrow_mut().take() {
                                ctx.render(layout, s);
                            }
                        })}
                    </div>
                });
            },
        );
    }
}
