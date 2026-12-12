//! Panel 页面的外壳：侧栏导航、面包屑、顶栏（全局搜索、应用条目与账户菜单）与内层页面内容。

use super::{context, PanelPage, ACCESS_DENIED};
use crate::fly::panel::hook_runtime::{
    attach_panel_hooks, panel_ambient, wrap_error_page, RenderedFragment,
};
use crate::fly::panel::{search, AppLink, Shared, TopbarCtx, ViewerTimezone};
use crate::sdui::panel::SubNavigation;
use crate::sdui::LiveComponent;
use crate::sdui::{
    Breadcrumb, OfflineNotice, PanelLayout, RenderCtx, RenderSink, RenderSsr, ResolvedNavigation,
    ResultView, SchemaNode, SchemaRender, Viewer, ViewerProfile, WarnWindow,
};
use std::sync::LazyLock;

/// 资料来源故障时每次 mount 都会走到这里，逐条 warn 会让日志量随页面打开速率增长。
static PROFILE_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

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

pub(in crate::fly::panel) async fn viewer_apps(shared: &Shared, viewer: &Viewer) -> Vec<AppLink> {
    shared.access.accessible_apps(viewer).await
}

impl PanelPage {
    /// 详情、编辑与新建页不在侧栏里，只借所属列表的条目激活。面包屑补上当前页标题，所属列表那一段因此成为可点的返回路径。
    fn nested_heading(&self) -> Option<String> {
        let trail = self.navigation.active_trail();
        let owner = trail.last()?;
        if owner.url_path().trim_end_matches('/') == self.path.trim_end_matches('/') {
            return None;
        }
        self.inner.as_ref().and_then(|inner| inner.heading())
    }

    /// 本页 `return_to` 记着的所属列表地址，面包屑的列表段据此带回列表原有的筛选、排序与分页。
    fn list_return(&self) -> Option<String> {
        let trail = self.navigation.active_trail();
        let owner = trail.last()?.url_path();
        let (_, query) = self.return_to.split_once('?')?;
        crate::fly::resource::return_to_list(query, owner)
    }

    fn breadcrumb(&self) -> Breadcrumb {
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
        breadcrumb
    }

    pub(super) fn render_shell(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let ambient = panel_ambient(
            &self.shared,
            &self.path,
            &self.return_to,
            self.timezone.as_str(),
            self.status(),
            self.has_inner_page && !self.missing && self.inner.is_some(),
        );
        let ctx = attach_panel_hooks(
            ctx.with_viewer_profile(&self.profile),
            &self.shared,
            ambient,
        );
        let content = context::scope_sync(&self.shared.defaults, &self.timezone, || {
            RenderedFragment::capture(|inner_sink| match self.inner.as_ref() {
                None => wrap_error_page(
                    &ctx,
                    |s| {
                        ctx.render(
                            ResultView::forbidden().subtitle(crate::fly::i18n::msg(ACCESS_DENIED)),
                            s,
                        );
                    },
                    inner_sink,
                ),
                Some(inner) => inner.render(ctx, inner_sink),
            })
        });
        let mut live = Vec::new();
        if ctx.viewer().is_some() {
            live.extend(
                self.search
                    .as_ref()
                    .map(|state| search::render(&ctx, state)),
            );
            live.extend(
                self.shared
                    .timezone_switcher
                    .as_ref()
                    .map(|switcher| switcher.render(&ctx, &self.timezone)),
            );
            live.extend(self.inbox.as_ref().map(|inbox| inbox.render(&ctx)));
        }
        Shell {
            shared: &self.shared,
            navigation: &self.navigation,
            sub_navigation: self.sub_navigation.as_ref(),
            profile: &self.profile,
            apps: &self.apps,
            timezone: &self.timezone,
            return_to: &self.return_to,
            api_tokens_url: self.api_tokens_url.as_deref(),
            breadcrumb: self.breadcrumb(),
            heading: None,
            tab_title: self.inner.as_ref().and_then(|inner| inner.heading()),
            tracked: self.status() != Some(404),
            live: Some(live),
        }
        .render(&ctx, content, sink);
    }
}

/// 侧栏、面包屑与顶栏。Livecell 页面带断线提示与 `live` 里的全局搜索、通知中心；
/// 不经 Livecell 连接的页面（导入页）没有它们，标题由外壳给出。
pub(in crate::fly::panel) struct Shell<'a> {
    pub shared: &'a Shared,
    pub navigation: &'a ResolvedNavigation,
    pub sub_navigation: Option<&'a SubNavigation>,
    pub profile: &'a ViewerProfile,
    pub apps: &'a [AppLink],
    pub timezone: &'a ViewerTimezone,
    pub return_to: &'a str,
    pub api_tokens_url: Option<&'a str>,
    pub breadcrumb: Breadcrumb,
    pub heading: Option<String>,
    /// 多标签页栏里的标题：内层页面的页头，页头由内层组件自己渲染，外壳拿不到它的 `heading`。
    pub tab_title: Option<String>,
    /// `false` 的页面（记录不存在）不带多标签页栏，打开它不会在栏里留下标签。
    pub tracked: bool,
    pub live: Option<Vec<SchemaNode>>,
}

impl Shell<'_> {
    pub(in crate::fly::panel) fn render(
        self,
        ctx: &RenderCtx<'_>,
        content: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let topbar = ctx.viewer().map(|viewer| TopbarCtx {
            viewer,
            profile: self.profile,
            return_to: self.return_to,
            links: self.shared.account_links.as_ref(),
            api_tokens_url: self.api_tokens_url,
            defaults: &self.shared.defaults,
            timezone: self.timezone,
            access: &*self.shared.access,
        });
        let content = wrap_impersonation_banner(ctx, topbar.as_ref(), content);
        let base = match (
            &self.shared.tenant_parameter,
            ctx.viewer().and_then(|v| v.tenant()),
        ) {
            (Some(param), Some(tenant)) => {
                self.shared.base.replace(&format!("{{{param}}}"), tenant)
            }
            _ => self.shared.base.clone(),
        };
        let mut layout = PanelLayout::make()
            .brand(self.shared.brand.clone())
            .navigation(self.navigation.clone())
            .child(content);
        if !base.contains('{') {
            layout = layout.base_path(base);
        }
        let mut layout = self
            .shared
            .layout
            .apply(layout, &self.shared.id, self.tracked);
        if !self.shared.theme_switch {
            layout = layout.without_theme_switch();
        }
        for footer in &self.shared.sidebar_footers {
            layout = layout.sidebar_footer(footer.clone());
        }
        let apps = if self.apps.is_empty() {
            &self.shared.apps
        } else {
            self.apps
        };
        let launcher_url = self
            .shared
            .effective_app_launcher_url()
            .and_then(|raw| resolve_app_launcher_url(&raw, ctx.viewer()));
        if let Some(url) = launcher_url.as_deref() {
            layout = layout.app_launcher(
                url.to_owned(),
                crate::fly::i18n::text(ctx, "fly-app-launcher", &[]),
            );
        }
        if let Some(switcher) = crate::fly::panel::apps::render(
            ctx,
            apps,
            self.shared.app_switcher_mode,
            launcher_url.as_deref(),
        ) {
            layout = layout.app_switcher(switcher);
        }
        if let Some(sub_navigation) = self.sub_navigation {
            layout = layout.sub_navigation(sub_navigation.clone());
        }
        if let Some(heading) = self.heading {
            layout = layout.heading(heading);
        }
        if let Some(title) = self.tab_title {
            layout = layout.tab_title(title);
        }
        if self.breadcrumb.len() > 1 {
            layout = layout.breadcrumb(self.breadcrumb);
        }
        let offline_notice = self.live.is_some();
        if let Some(topbar) = topbar {
            for item in self.live.into_iter().flatten() {
                layout = layout.topbar_end(item);
            }
            for item in host_topbar_end_items(self.shared, ctx, &topbar, false) {
                layout = layout.topbar_end(item);
            }
        }
        let layout = std::cell::RefCell::new(Some(layout));
        sink.render(kxed_view::view! {
            <div class="kxed-fly">
                {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                    if offline_notice {
                        ctx.render(OfflineNotice::make(), s);
                    }
                    if let Some(layout) = layout.borrow_mut().take() {
                        ctx.render(layout, s);
                    }
                })}
            </div>
        });
    }
}

/// 展开 `app_launcher_url` 中的 `{scheme}` / `{host}` 占位符，与 Spoke `login_url` / `AppLink` 口径一致。
/// 无占位符时原样返回；若存在占位符但当前 `Viewer` 缺少请求 `Host` 或仍有未解析占位符则返回 `None`。
pub(in crate::fly::panel) fn resolve_app_launcher_url(
    raw: &str,
    viewer: Option<&Viewer>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let needs_host = trimmed.contains("{host}");
    let needs_scheme = trimmed.starts_with("{scheme}://");
    if !needs_host && !needs_scheme {
        return Some(trimmed.to_owned());
    }
    let viewer = viewer?;
    let mut expanded = if let Some(rest) = trimmed.strip_prefix("{scheme}://") {
        let scheme = viewer.request_scheme().unwrap_or("http");
        format!("{scheme}://{rest}")
    } else {
        trimmed.to_owned()
    };
    if needs_host {
        let host = viewer.request_host()?;
        let formatted = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        expanded = expanded.replacen("{host}", &formatted, 1);
    }
    (!expanded.contains('{') && !expanded.contains('}')).then_some(expanded)
}

/// 供 `PanelLayout`（`Shell::render`）与 `AppLayout`（`PanelFrame::render_app_page`）共用的模拟横幅包装。
pub(in crate::fly::panel) fn wrap_impersonation_banner(
    ctx: &RenderCtx<'_>,
    topbar: Option<&TopbarCtx<'_>>,
    content: impl RenderSsr,
) -> SchemaNode {
    let mut has_banner = false;
    let banner = topbar.map(|topbar| {
        RenderedFragment::capture(|sink| {
            has_banner = topbar.render_impersonation_banner(ctx, sink);
        })
    });
    if has_banner {
        let banner = banner.unwrap_or_default();
        return RenderedFragment::capture(|sink| {
            sink.render(kxed_view::view! {
                <div class="kxed-fly-impersonating">
                    {kxed_view::Lazy::new(|s: &mut RenderSink<'_>| {
                        banner.render_to(s);
                        content.render_to(s);
                    })}
                </div>
            });
        })
        .into_node();
    }
    RenderedFragment::capture(|sink| content.render_to(sink)).into_node()
}

/// 供 `PanelLayout` 与 `AppLayout` 共用的宿主顶栏右侧工具项装配：可选时区切换、语言切换、自定义 `topbar_items` 与账户菜单。
pub(in crate::fly::panel) fn host_topbar_end_items(
    shared: &Shared,
    ctx: &RenderCtx<'_>,
    topbar: &TopbarCtx<'_>,
    include_timezone: bool,
) -> Vec<SchemaNode> {
    let mut items = Vec::new();
    if include_timezone {
        if let Some(switcher) = &shared.timezone_switcher {
            items.push(switcher.render(ctx, topbar.timezone()));
        }
    }
    if let Some(switcher) = &shared.locale_switcher {
        if let Some(node) = switcher.render(ctx) {
            items.push(node);
        }
    }
    for item in &shared.topbar_items {
        items.push(RenderedFragment::capture(|sink| item(ctx, topbar, sink)).into_node());
    }
    if shared.account_menu {
        items.extend(topbar.account_menu(ctx));
    }
    items
}
