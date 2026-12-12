mod admin;
mod brand;
mod db;
mod home;
mod media;
mod roles;
mod seed;
mod shop;
#[cfg(test)]
mod tests;

use kxed::plugins::livecell::{FlyAccountPlugin, Layout, LivecellPlugin};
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
    let livecell = LivecellPlugin::new()
        .with_layout(Layout::new().with_head(brand::head_tags))
        .page(home::PATH, home::Home::default)?;
    let runtime = livecell.runtime();
    let accounts = FlyAccountPlugin::seaorm("/account", admin::HOME, db::account_tables())?
        .with_role_labels([(roles::OWNER, "所有者".into())])
        .with_account_brand(brand::account_brand())
        .with_login_subheading(format!(
            "演示账号 {}，密码 {}，演示数据每次重启重置",
            shop::DEMO_USERNAME,
            shop::DEMO_PASSWORD
        ))
        .with_panels(move |ready| admin::register(&ready, &runtime));
    let app = App::new()
        .config(loader)
        .routes(|router| {
            router.route(media::ROUTE, get(media::product_image));
            brand::routes(router);
            router.fallback(kxed::plugins::livecell::not_found_page);
        })
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<db::Migrator>(db::lock())
                .seed::<seed::DemoSeeder>(),
        )
        .plugin(accounts)
        .plugin(seed::ResetDemo);
    Ok(app)
}
