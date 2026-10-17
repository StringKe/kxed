mod config;
mod db;
mod home;
mod i18n;
#[cfg(test)]
mod locales;
mod orders;
mod seed;
mod topbar;

use kxed::plugins::livecell::fly::{self, Panel};
use kxed::plugins::livecell::sdui::Brand;
use kxed::plugins::livecell::{FlyAccountPlugin, LivecellPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    // 可协商的语言写在 config/livecell.toml 的 `[i18n]`，目录必须覆盖其中每一种。
    let livecell =
        LivecellPlugin::new().catalog(fly::i18n::catalog()?.add_sources(i18n::SOURCES)?.build());
    let runtime = livecell.runtime();
    // 账户与订单都要连上库才能构造，回调在 start 时拿到账户句柄与 `SeaOrmPlugin` 的连接。
    let accounts =
        FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders")?.panels(move |ready| {
            let orders = orders::Orders::new(ready.connection(), ready.accounts())?;
            let links = topbar::AccountLinks {
                profile: ready.accounts().path("profile"),
                sign_out: ready.accounts().path("logout"),
            };
            Panel::new("admin", "/t/{tenant}", ready.accounts())
                .brand(Brand::make(i18n::MESSAGES.label("order-brand")))
                .tenant_parameter("tenant")
                .tools(move |ctx, viewer, profile| topbar::render(ctx, viewer, profile, &links))
                .hidden_page("/", home::Home::default)
                .resource(move || orders.clone())
                .register(&runtime)?;
            Ok(())
        });
    App::new()
        // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用按工作目录或 KXED_CONFIG_DIR 读取。
        .config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(db::lock())
                .seed::<seed::DemoSeeder>(),
        )
        .plugin(accounts)
        .run()
        .await
}
