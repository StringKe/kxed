mod config;
mod db;
mod home;
mod i18n;
mod invite;
#[cfg(test)]
mod locales;
mod login;
mod orders;
mod roles;
mod seed;
mod signup;
mod tenants;
#[cfg(test)]
mod tests;

use kxed::plugins::livecell::fly::account::Operators;
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{FlyAccountPlugin, LivecellPlugin};
use kxed::plugins::notify::NotifyPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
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
    let livecell = LivecellPlugin::new().with_messages(&i18n::MESSAGES)?;
    let runtime = livecell.runtime();
    // 租户 admin 管本租户成员；用户管理只给单独的运维租户 ops 里的 operator，停用与重置密码对账户的全部租户生效。
    // 两项登记在 plugin 上：`fly member` 命令据此保住租户里的 admin，`config check` 不启动就能核对运维范围。
    let operators = Operators::new(seed::OPERATIONS, [roles::OPERATOR]);
    // 账户与订单都要连上库才能构造，回调在 start 时拿到账户句柄与 `SeaOrmPlugin` 的连接。
    let accounts = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?
        .with_roles::<roles::Roles>()
        .with_operators(operators)
        .with_registration()
        .with_panels(move |ready| {
            let accounts = ready.accounts();
            let orders = orders::Orders::new(ready.connection(), accounts.clone())?;
            // 订单明细是订单下的 HasMany 关联页，注册在 Panel 之外。
            orders::lines::pages(&orders, &ready.connection())?.register(&runtime)?;
            let overview = orders.clone();
            let members = accounts.members_resource::<roles::Roles>()?;
            let users = accounts.users_resource::<roles::Roles>()?;
            // 通知中心读的是 `NotifyPlugin` 的站内信，facade 同时开了 `livecell-fly` 与 `notify` 才有。
            let notifications = ready
                .notifications()
                .ok_or("the notification center needs the kxed `notify` feature")?;
            // 运维 Panel 挂在根路径，租户目录就是它的列表页；没有上一级，无权账户的出口是账户页。
            Panel::new("ops", "/", accounts.clone())
                .brand(Brand::make(i18n::MESSAGES.label("ops-brand")))
                .resource(tenants::Tenants::new(ready.connection(), accounts.clone()))
                .register(&runtime)?;
            // 顶栏的用户菜单与租户切换器由 Panel 按 `FlyAccounts` 的账户路由缺省渲染。
            Panel::new("admin", "/t/{tenant}", accounts)
                .brand(Brand::make(i18n::MESSAGES.label("order-brand")))
                .tenant_parameter("tenant")
                .with_global_search()
                .database_notifications(notifications)
                .dashboard("/", move || home::Home::new(overview.clone()))
                .resource(orders)
                .resource(members)
                .resource(users)
                .register(&runtime)?;
            Ok(())
        });
    let app = App::new()
        .config(loader)
        .routes(|router| {
            router
                .route(invite::ROUTE, post(invite::invite))
                .route(login::ROUTE, post(login::login))
                .route(login::TWO_FACTOR_ROUTE, post(login::two_factor))
                .route(signup::ROUTE, post(signup::signup));
        })
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(db::lock())
                .seed::<seed::DemoSeeder>(),
        )
        .plugin(NotifyPlugin::new())
        .plugin(accounts);
    Ok(app)
}
