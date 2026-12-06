#[cfg(test)]
mod acting;
mod brand;
mod config;
mod db;
mod home;
mod i18n;
mod icons;
mod impersonation;
mod invite;
#[cfg(test)]
mod locales;
mod login;
mod notice;
mod ops;
mod orders;
mod roles;
mod seed;
mod settings;
mod signup;
mod tenants;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPrincipal;
use kxed::plugins::inspect::InspectPlugin;
use kxed::plugins::livecell::fly::account::{Operators, Tenancy};
use kxed::plugins::livecell::fly::{Label, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{FlyAccountPlugin, Layout, LivecellPlugin, Text};
use kxed::plugins::notify::NotifyPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::settings::SettingsPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用按工作目录或 KXED_CONFIG_DIR 读取。
    build_app(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))?
        .run()
        .await
}

fn build_app(loader: ConfigLoader) -> kxed::Result<App> {
    // 可协商的语言写在 config/i18n.toml 的 `supported`，目录必须覆盖其中每一种。
    let livecell = LivecellPlugin::new()
        .with_layout(Layout::new().with_head(brand::head_tags))
        .with_messages(&i18n::MESSAGES)?;
    let runtime = livecell.runtime();
    // 租户 admin 管本租户成员；用户管理只给单独的运维租户 ops 里的 operator，停用与重置密码对账户的全部租户生效。
    // 两项登记在 plugin 上：`fly member` 命令据此保住租户里的 admin，`config check` 不启动就能核对运维范围。
    let operators = Operators::in_tenant(seed::OPERATIONS, [roles::OPERATOR])
        .label(roles::OPERATOR, Text::msg("role-operator"));
    // 「以此用户身份」的准入；用户管理页只在登记了 `Policy<AuthPrincipal>` 时给这个链接。
    let impersonation = impersonation::Impersonation::default();
    let staff = impersonation.clone();
    // 账户与订单都要连上库才能构造，回调在 start 时拿到账户句柄与 `SeaOrmPlugin` 的连接。
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
        .with_tenancy(Tenancy::Multi)
        .with_roles::<roles::Roles>()
        .with_operators(operators)
        .with_registration()
        .with_account_brand(brand::account_brand("kxed"))
        .with_panels(move |ready| {
            let accounts = ready.accounts();
            staff.install(accounts.clone());
            let orders = orders::Orders::new(ready.connection(), accounts.clone())?;
            // 订单明细是订单下的 HasMany 关联页，挂进 Panel 后带后台外壳，面包屑链回所属订单。
            let lines = orders::lines::pages(&orders, &ready.connection())?;
            let overview = orders.clone();
            let members = accounts.members_resource::<roles::Roles>()?;
            let users = accounts.users_resource::<roles::Roles>()?;
            let tenants = accounts.tenants_resource::<roles::Roles>()?;
            // 通知中心读的是 `NotifyPlugin` 的站内信，facade 同时开了 `livecell-fly` 与 `notify` 才有。
            let notifications = ready
                .notifications()
                .ok_or("the notification center needs the kxed `notify` feature")?;
            // 顶栏的用户菜单与租户切换器由 Panel 按 `FlyAccounts` 的账户路由缺省渲染。
            Panel::new("admin", "/t/{tenant}", accounts)
                .brand(
                    Brand::make(i18n::MESSAGES.label("order-brand"))
                        .logo_image(brand::LOGO_MARK, ""),
                )
                .tenant_parameter("tenant")
                .with_global_search()
                .database_notifications(notifications)
                .dashboard("/", move || home::Home::new(overview.clone()))
                .group(
                    Label::new(|page| i18n::MESSAGES.text(page, "nav-orders")),
                    |panel| {
                        panel.resource(orders).page(
                            orders::board::PATH,
                            Label::new(|page| i18n::MESSAGES.text(page, "order-board"))
                                .icon(icons::svg("truck")),
                            orders::board::Board::new,
                        )
                    },
                )
                .relation::<orders::Orders>(lines)
                .group(
                    Label::new(|page| i18n::MESSAGES.text(page, "nav-access")),
                    |panel| panel.resource(members).resource(users).resource(tenants),
                )
                .register(&runtime)?;
            Ok(())
        });
    let app = App::new()
        .config(loader)
        .policy::<AuthPrincipal>(impersonation)
        .policy::<orders::entity::Model>(orders::OrderPolicy)
        .routes(|router| {
            brand::routes(router);
            router
                .route(login::ROUTE, post(login::login))
                .route(login::TWO_FACTOR_ROUTE, post(login::two_factor))
                .route(signup::ROUTE, post(signup::signup))
                .fallback(kxed::plugins::livecell::not_found_page);
        })
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(db::lock())
                .seed::<seed::DemoSeeder>(),
        )
        .plugin(SettingsPlugin::new())
        .plugin(NotifyPlugin::new())
        .plugin(InspectPlugin::new())
        .plugin(accounts)
        .plugin(ops::OpsPanel);
    Ok(app)
}
