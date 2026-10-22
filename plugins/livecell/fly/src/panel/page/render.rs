//! Panel 页面的外壳：侧栏导航、面包屑、顶栏（全局搜索、应用条目与账户菜单）与内层页面内容。

use super::{PanelPage, ACCESS_DENIED};
use crate::panel::{search, TopbarCtx};
use kxed_livecell_sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_sdui::{
    Breadcrumb, Html, OfflineNotice, PanelLayout, RenderCtx, ResultView, SchemaRender,
};

impl PanelPage {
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

    pub(super) fn render_shell(&self, ctx: RenderCtx<'_>) -> Html {
        let ctx = ctx.with_viewer_profile(&self.profile);
        let content = self.inner.as_ref().map_or_else(
            || ctx.render(ResultView::forbidden().subtitle(crate::i18n::msg(ACCESS_DENIED))),
            |inner| inner.render(ctx),
        );
        let breadcrumb = self.breadcrumb();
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
            if let Some(state) = &self.search {
                layout = layout.topbar_end(search::render(&ctx, state));
            }
            if let Some(inbox) = &self.inbox {
                layout = layout.topbar_end(inbox.render(&ctx));
            }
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
}
