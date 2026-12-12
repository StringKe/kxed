use super::frame::{PanelFrame, PanelFrameView};
use super::hook_runtime::with_frame_ctx;
use super::page::{host_topbar_end_items, resolve_app_launcher_url, wrap_impersonation_banner};
use super::TopbarCtx;
use crate::hooks::HookLayoutKind;
use crate::sdui::panel::{AppLayout, SubNavigation};
use crate::sdui::{render_with_assets, Language, RenderSink, RenderSsr, SchemaRender};
use std::cell::RefCell;

impl PanelFrame {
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
