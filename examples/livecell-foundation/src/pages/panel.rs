//! Panel 骨架页：sidebar、导航树与面包屑。可见性裁剪是异步的而 render 是同步的，
//! 因此导航在 mount 里 await 一次并存进组件，render 只读那份快照。

use kxed::plugins::livecell::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::{
    navigation_badge_html, navigation_badge_name_html, navigation_badge_name_target,
    navigation_badge_target, Action, Brand, Breadcrumb, Color, ComponentEvent, ContentWidth,
    EventCtx, Html, Link, LiveComponent, LiveError, LiveResult, LiveResultExt, MountCtx,
    Navigation, NavigationAccess, NavigationGroup, NavigationItem, PanelLayout, RenderCtx,
    ResolvedNavigation, SchemaRender, TenantChoice, TenantSwitcher, UserMenu, Viewer,
};

/// Users 条目的延迟徽章 key 与补计数的动作：首屏只渲染空壳，点「Load user count」后推送端补上计数与折叠名称说明。
const USERS_BADGE: &str = "users";
const LOAD_USER_COUNT: &str = "load_user_count";

/// 示例用的裁剪器：匿名访客看不见 `/private`。真实宿主把它接到自己的 authz 服务，
/// 与 runtime 的 `NavigationAuthorizer` 应当是同一个判定来源。
struct PublicOnly;

impl NavigationAccess for PublicOnly {
    async fn allows(&self, url: &str, viewer: &Viewer) -> Result<bool, String> {
        Ok(!url.starts_with("/private") || viewer.is_authenticated())
    }
}

const TENANTS: [(&str, &str); 3] = [
    ("acme", "Acme"),
    ("globex", "Globex"),
    ("initech", "Initech"),
];

/// 「Order detail」与「Overlays」同首字，折叠侧栏的徽记写成 `Or` 与 `Ov`；Notes 带同步计数，
/// 折叠后收成角标圆点，计数进名称说明；Users 带延迟徽章，计数由事件推送。
fn navigation() -> Navigation {
    let users = NavigationItem::make("Users", "/users")
        .key(USERS_BADGE)
        .deferred_badge();
    Navigation::new()
        .group(NavigationGroup::make("Content").items([
            NavigationItem::make("Editors", "/editors"),
            NavigationItem::make("Notes", "/notes").badge_text("3"),
        ]))
        .group(NavigationGroup::make("Workspace").items([
            NavigationItem::make("Panel", "/panel"),
            users,
            NavigationItem::make("Order detail", "/detail"),
            NavigationItem::make("Overlays", "/overlays"),
            NavigationItem::make("Private", "/private"),
        ]))
}

/// 顶栏的用户菜单，浏览器回归据此核对它与 Menu 相同的键盘行为。
fn account_menu() -> Html {
    UserMenu::make("Ada Lovelace")
        .subtitle("Admin")
        .link(Link::make("Users", "/users"))
        .link(Link::make("Notes", "/notes"))
        .align_end()
        .render()
}

/// 导航式租户切换器，浏览器回归据此核对键盘行为与选中后的去向。示例没有身份体系，租户只写在查询串里，
/// 选中即整页打开 `/panel?tenant=<id>`；可信身份带租户的宿主改用确认页或 `submit_to`，见 SDUI.md 的 TenantSwitcher。
fn tenant_switcher(current: &str) -> Html {
    TenantSwitcher::make(
        TENANTS
            .into_iter()
            .map(|(id, name)| TenantChoice::new(id, name).with_current(id == current)),
    )
    .heading("Tenants")
    .path_template("/panel?tenant={tenant}")
    .external()
    .align_end()
    .render()
}

pub struct PanelPage {
    navigation: ResolvedNavigation,
    tenant: &'static str,
}

impl Default for PanelPage {
    fn default() -> Self {
        Self {
            navigation: ResolvedNavigation::default(),
            tenant: TENANTS[0].0,
        }
    }
}

impl LiveComponent for PanelPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.navigation = navigation()
            .resolve(&PublicOnly, ctx.viewer(), ctx.path())
            .await
            .or_unavailable()?;
        let chosen = ctx.query().and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("tenant="))
        });
        if let Some((id, _)) = TENANTS.into_iter().find(|(id, _)| Some(*id) == chosen) {
            self.tenant = id;
        }
        Ok(())
    }

    /// 计数只补徽章与名称说明两个 morph 目标，不重渲整页，否则空壳会把推送的计数盖掉。
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != LOAD_USER_COUNT {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let count = super::users::SEEDED.to_string();
        let name = navigation_badge_name_html(USERS_BADGE, "Users", &count, &*ctx);
        ctx.patch(
            navigation_badge_target(USERS_BADGE),
            navigation_badge_html(USERS_BADGE, &count, Color::Primary),
        );
        ctx.patch(navigation_badge_name_target(USERS_BADGE), name);
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("Admin panel".to_string())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            PanelLayout::make()
                .brand(Brand::make("Foundation").url("/"))
                .navigation(self.navigation.clone())
                .breadcrumb(Breadcrumb::from_navigation(&self.navigation).text("Overview"))
                .topbar_end(tenant_switcher(self.tenant))
                .topbar_end(account_menu())
                .heading("Admin panel")
                .subheading("Sidebar, navigation and breadcrumb")
                .width(ContentWidth::Wide)
                .child(
                    HtmlP::new()
                        .data("panel-body", "")
                        .child(Html::text("Panel content area"))
                        .to_html(),
                )
                .child(ctx.render(Action::make(LOAD_USER_COUNT).label("Load user count"))),
        )
    }
}
