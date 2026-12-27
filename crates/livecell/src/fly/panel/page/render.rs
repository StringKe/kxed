//! Panel 页面的外壳：侧栏导航、面包屑、顶栏（全局搜索、应用条目与账户菜单）与内层页面内容。

use super::launcher::resolve_app_launcher_url;
use super::{ACCESS_DENIED, PanelPage, context};
use crate::fly::panel::hook_runtime::{
    RenderedFragment, attach_panel_hooks, panel_ambient, wrap_error_page,
};
use crate::fly::panel::{AppLink, Shared, TopbarCtx, ViewerTimezone, search};
use crate::sdui::LiveComponent;
use crate::sdui::panel::SubNavigation;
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

use super::shell_cache::SHELL_CONTENT_SLOT;

impl PanelPage {
    /// 详情、编辑与新建页不在侧栏里，只借所属列表的条目激活。面包屑补上当前页一段（`breadcrumb_label`，缺省是页头标题），所属列表那一段因此成为可点的返回路径。
    fn nested_heading(&self) -> Option<String> {
        let trail = self.navigation.active_trail();
        let owner = trail.last()?;
        if owner.url_path().trim_end_matches('/') == self.path.trim_end_matches('/') {
            return None;
        }
        let inner = self.inner.as_ref()?;
        // 页签页的标题常与所属菜单同名，用页签名才分得清是哪一个。
        let tab = || self.sub_navigation.as_ref()?.current_label();
        inner
            .breadcrumb_label()
            .or_else(tab)
            .or_else(|| inner.heading())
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
            if let Some((generic, url)) = &self.middle {
                let label = self.inner.as_ref().and_then(|inner| inner.parent_label());
                breadcrumb = breadcrumb.item(label.unwrap_or_else(|| generic.clone()), url.clone());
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
                None => {
                    let view = match &self.forbidden_subtitle {
                        Some(text) => ResultView::forbidden()
                            .page_heading()
                            .subtitle(text.clone())
                            .request_id(),
                        None => ResultView::forbidden()
                            .page_heading()
                            .subtitle(crate::fly::i18n::msg(ACCESS_DENIED))
                            .request_id(),
                    };
                    inner_sink.render(wrap_error_page(ctx, ctx.render(view)));
                }
                Some(inner) => inner.render(ctx, inner_sink),
            })
        });
        let tab_title = self.inner.as_ref().and_then(|inner| inner.heading());
        let status = self.status();
        let breadcrumb = self.breadcrumb();
        let cache_key = self.build_shell_cache_key(&ctx, tab_title.clone(), &breadcrumb, status);

        if let Some(ref key) = cache_key
            && self.try_render_cached_shell(key, &content, sink)
        {
            return;
        }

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
        let decorated = self
            .badges
            .as_ref()
            .map(|badges| badges.decorate(&self.navigation));
        let shell = Shell {
            shared: &self.shared,
            navigation: decorated.as_ref().unwrap_or(&self.navigation),
            sub_navigation: self.sub_navigation.as_ref(),
            profile: &self.profile,
            apps: &self.apps,
            timezone: &self.timezone,
            return_to: &self.return_to,
            api_tokens_url: self.api_tokens_url.as_deref(),
            breadcrumb,
            heading: None,
            tab_title,
            tracked: status != Some(404),
            live: Some(live),
        };
        let (shell_html, shell_assets) = crate::sdui::render_with_assets(|shell_sink| {
            shell.render(
                &ctx,
                crate::sdui::PreEscaped(SHELL_CONTENT_SLOT),
                shell_sink,
            );
        });
        self.store_shell_cache(cache_key, &shell_html, shell_assets, &content, sink);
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
                crate::fly::i18n::text(ctx, "fly-workspace", &[]),
            );
        }
        if let Some(switcher) = crate::fly::panel::apps::render(
            ctx,
            &self.shared.brand,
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
        let offline = offline_notice.then(|| ctx.render(OfflineNotice::make()));
        let layout = ctx.render(layout);
        sink.render(kxed_view::view! {
            <div class="kxed-fly">
                {(&offline, &layout)}
            </div>
        });
    }
}

/// 展开 `app_launcher_url` 中的 `{scheme}` / `{host}` 占位符，与 Spoke `login_url` / `AppLink` 口径一致。
/// 无占位符时原样返回；若存在占位符但当前 `Viewer` 缺少请求 `Host` 或仍有未解析占位符则返回 `None`。
/// 供 `PanelLayout`（`Shell::render`）与 `AppLayout`（`PanelFrame::render_app_page`）共用的模拟横幅包装。
pub(in crate::fly::panel) fn wrap_impersonation_banner(
    ctx: &RenderCtx<'_>,
    topbar: Option<&TopbarCtx<'_>>,
    content: impl RenderSsr,
) -> SchemaNode {
    let mut has_banner = false;
    let banner = topbar.map(|topbar| {
        RenderedFragment::capture(|sink| has_banner = topbar.render_impersonation_banner(ctx, sink))
    });
    if has_banner {
        let banner = banner.unwrap_or_default();
        return RenderedFragment::capture(|sink| {
            sink.render(kxed_view::view! {
                <div class="kxed-fly-impersonating">
                    {(&banner, &content)}
                </div>
            });
        })
        .into_node();
    }
    RenderedFragment::capture(|sink| sink.render(content)).into_node()
}

/// 供 `PanelLayout` 与 `AppLayout` 共用的宿主顶栏右侧工具项装配：可选时区切换、语言切换、自定义 `topbar_items` 与账户菜单。
pub(in crate::fly::panel) fn host_topbar_end_items(
    shared: &Shared,
    ctx: &RenderCtx<'_>,
    topbar: &TopbarCtx<'_>,
    include_timezone: bool,
) -> Vec<SchemaNode> {
    let mut items = Vec::new();
    if include_timezone && let Some(switcher) = &shared.timezone_switcher {
        items.push(switcher.render(ctx, topbar.timezone()));
    }
    if let Some(switcher) = &shared.locale_switcher
        && let Some(node) = switcher.render(ctx)
    {
        items.push(node);
    }
    for item in &shared.topbar_items {
        items.push(RenderedFragment::capture(|sink| item(ctx, topbar, sink)).into_node());
    }
    if shared.account_menu {
        items.extend(topbar.account_menu(ctx));
    }
    items
}
