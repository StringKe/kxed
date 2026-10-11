//! Panel 骨架页：sidebar、导航树与面包屑。可见性裁剪是异步的而 render 是同步的，
//! 因此导航在 mount 里 await 一次并存进组件，render 只读那份快照。

use kxed::plugins::livecell::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::{
    Brand, Breadcrumb, ContentWidth, Html, LiveComponent, LiveResult, LiveResultExt, MountContext,
    Navigation, NavigationAccess, NavigationGroup, NavigationItem, PanelLayout, RenderContext,
    ResolvedNavigation, SchemaRender, Viewer,
};

/// 示例用的裁剪器：匿名访客看不见 `/private`。真实宿主把它接到自己的 authz 服务，
/// 与 runtime 的 `NavigationAuthorizer` 应当是同一个判定来源。
struct PublicOnly;

impl NavigationAccess for PublicOnly {
    async fn allows(&self, url: &str, viewer: &Viewer) -> Result<bool, String> {
        Ok(!url.starts_with("/private") || viewer.is_authenticated())
    }
}

fn navigation() -> Navigation {
    Navigation::new()
        .group(NavigationGroup::make("Content").items([
            NavigationItem::make("Editors", "/editors"),
            NavigationItem::make("Notes", "/notes"),
        ]))
        .group(NavigationGroup::make("Workspace").items([
            NavigationItem::make("Panel", "/panel"),
            NavigationItem::make("Users", "/users"),
            NavigationItem::make("Order detail", "/detail"),
            NavigationItem::make("Private", "/private"),
        ]))
}

#[derive(Default)]
pub struct PanelPage {
    navigation: ResolvedNavigation,
}

impl LiveComponent for PanelPage {
    async fn mount(&mut self, context: &mut MountContext<'_>) -> LiveResult {
        self.navigation = navigation()
            .resolve(&PublicOnly, context.viewer(), context.path())
            .await
            .or_unavailable()?;
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("Admin panel".to_string())
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(
            PanelLayout::make()
                .brand(Brand::make("Foundation").url("/"))
                .navigation(self.navigation.clone())
                .breadcrumb(Breadcrumb::from_navigation(&self.navigation).text("Overview"))
                .heading("Admin panel")
                .subheading("Sidebar, navigation and breadcrumb")
                .width(ContentWidth::Wide)
                .child(
                    HtmlP::new()
                        .data("panel-body", "")
                        .child(Html::text("Panel content area"))
                        .to_html(),
                ),
        )
    }
}
