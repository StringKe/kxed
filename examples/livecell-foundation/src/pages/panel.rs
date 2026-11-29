//! Panel 骨架页：包含 sidebar、导航树与面包屑；可见性裁剪在 `mount` 中异步完成后存入组件，`render` 同步读取快照。

use kxed::plugins::livecell::elements::{HtmlA, HtmlDiv, HtmlP, HtmlSpan, HtmlStrong, ToHtml};
use kxed::plugins::livecell::sdui::{
    navigation_badge_html, navigation_badge_name_html, navigation_badge_name_target,
    navigation_badge_target, Action, Brand, Breadcrumb, Color, ComponentEvent, ContentWidth,
    EventCtx, Html, Link, LiveComponent, LiveError, LiveResult, LiveResultExt, MountCtx,
    Navigation, NavigationAccess, NavigationGroup, NavigationItem, PanelLayout, RenderCtx,
    ResolvedNavigation, SchemaRender, Stat, StatWidget, TenantChoice, TenantSwitcher, UserMenu,
    Viewer, Widgets,
};

/// Users 条目的延迟徽章 key 与补计数的动作：首屏只渲染空壳，点「Load user count」后推送端补上计数与折叠名称说明。
const USERS_BADGE: &str = "users";
const LOAD_USER_COUNT: &str = "load_user_count";

/// 示例裁剪器：匿名访客不可见 `/private`；宿主应用接入自身授权服务并与 runtime 的 `NavigationAuthorizer` 保持同源判定。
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

/// 「Order detail」与「Overlays」同首字，折叠侧栏徽记区分写为 `Or` 与 `Ov`；Notes 携带同步计数，Users 携带事件推送的延迟徽章。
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

/// 导航式租户切换器：示例租户通过查询参数切换，选中后整页打开 `/panel?tenant=<id>`；带可信身份的宿主改用确认页或 `submit_to`。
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
        let name = navigation_badge_name_html(USERS_BADGE, "Users", &count, &ctx);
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
        let stats = Widgets::make().widget(
            StatWidget::make()
                .heading("Workspace overview")
                .column_span(2u8)
                .stat(
                    Stat::number("Seeded users", super::users::SEEDED as i64).color(Color::Primary),
                )
                .stat(Stat::number("Demo routes", 14_i64).color(Color::Success))
                .stat(Stat::make("Tenant", self.tenant).color(Color::Info)),
        );
        let tiles = [
            (
                "/detail",
                "Order detail",
                "Infolist, StatWidget & ECharts 6.1 Bar/Line",
            ),
            (
                "/users",
                "Users table",
                "Search, sort, bulk actions & pagination",
            ),
            (
                "/components",
                "Field & widget states",
                "Rating, PinInput, TreeSelect & ViewState",
            ),
            (
                "/overlays",
                "Overlays & menus",
                "Modal, Drawer, Tooltip & row menus",
            ),
            (
                "/editors",
                "Editors",
                "RichText, CodeEditor & MarkdownEditor",
            ),
            (
                "/notes",
                "Fly Notes resource",
                "CRUD table, create/edit forms & export",
            ),
        ]
        .into_iter()
        .map(|(href, title, desc)| {
            HtmlA::new()
                .class("foundation-panel-tile")
                .href(href)
                .data("livecell-navigate", "")
                .child(HtmlStrong::new().child(Html::text(title)).to_html())
                .child(HtmlSpan::new().child(Html::text(desc)).to_html())
                .to_html()
        });
        let action_bar = HtmlDiv::new()
            .class("foundation-panel-actions")
            .child(
                ctx.render(
                    Action::make(LOAD_USER_COUNT)
                        .label("Load user count")
                        .primary(),
                ),
            )
            .child(
                HtmlP::new()
                    .class("foundation-status")
                    .data("panel-body", "")
                    .child(Html::text("Panel content area"))
                    .to_html(),
            )
            .to_html();
        ctx.render(
            PanelLayout::make()
                .brand(
                    Brand::make("Foundation")
                        .logo_image(crate::brand::LOGO_MARK, "")
                        .url("/"),
                )
                .navigation(self.navigation.clone())
                .breadcrumb(Breadcrumb::from_navigation(&self.navigation).text("Overview"))
                .topbar_end(tenant_switcher(self.tenant))
                .topbar_end(account_menu())
                .heading("Admin panel")
                .subheading("Sidebar, navigation and breadcrumb")
                .width(ContentWidth::Wide)
                .child(action_bar)
                .child(ctx.render(stats))
                .child(
                    HtmlDiv::new()
                        .class("foundation-panel-grid")
                        .children(tiles)
                        .to_html(),
                ),
        )
    }
}
