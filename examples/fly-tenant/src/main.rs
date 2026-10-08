mod config;
mod db;
#[cfg(test)]
mod locales;
mod orders;
mod seed;

use config::FlyTenantConfig;
use kxed::audit::ActorIdKind;
use kxed::plugins::auth::{AuthPlugin, SqlAuthStore};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::seaorm::DatabaseConfig;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{SessionPlugin, SqlSessionStore};
use kxed::prelude::*;
use kxed::RuntimeConfig;
use std::sync::Arc;

const TOTP_ISSUER: &str = "kxed-fly-tenant";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let (database_config, tenant, runtime_config) = App::exit_on_config_error(load_config())?;
    // 预检只校验配置，不连库也不迁移；声明过的 plugin 照样认领 session、auth 与 livecell 配置。
    if kxed::config_check_requested() {
        return app(runtime_config).run().await;
    }
    let database = db::open(&database_config).await?;

    let service = Arc::new(SeaOrmAccountService::new(
        database.clone(),
        tenant.totp_key(),
        TOTP_ISSUER,
    )?);
    seed::seed(&service, tenant.seed_password.expose_secret()).await?;
    drop(tenant);
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt).await?;
    let auth_store = SqlAuthStore::new(database.clone(), "fly-tenant").await?;
    SqlSessionStore::migrate(&database).await?;
    let sessions = SqlSessionStore::new(database.clone()).await?;

    let accounts = Arc::new(FlyAccounts::new(
        "/account",
        "/t/{tenant}/orders",
        service.clone(),
    )?);
    let orders = orders::Orders::new(database.clone(), service)?;
    let panel = Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .resource(move || orders.clone());
    // 可协商的语言写在 config/livecell.toml 的 `[i18n]`，目录必须覆盖其中每一种，否则启动失败。
    let plugin = LivecellPlugin::new().catalog(panel.build_catalog()?);
    panel.register(&plugin.runtime())?;

    app(runtime_config)
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::sql(sessions))
        .plugin(
            AuthPlugin::new()
                .with_store(Arc::new(auth_store), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(plugin)
        .run()
        .await
}

/// 预检模式下这里的错误经 `App::exit_on_config_error` 打印报告并以 78 退出，不是以 1 退出的裸错误。
fn load_config() -> kxed::Result<(Arc<DatabaseConfig>, Arc<FlyTenantConfig>, RuntimeConfig)> {
    // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用按工作目录或 KXED_CONFIG_DIR 读取。
    // 未声明的路径默认要求登录；账户路由自己校验会话，登录与二次验证入口必须匿名可达。
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .with_override("auth.anonymous_paths", ["/account"])?
        .load()?;
    // `database.url` 没有默认值：每个进程各开一个默认文件时，登录态、限流计数与订单会按进程分裂，而且不会报错。
    let database_config = repository.section::<DatabaseConfig>()?;
    let tenant = repository.section::<FlyTenantConfig>()?;
    Ok((
        database_config,
        tenant,
        RuntimeConfig::from_repository(repository)?,
    ))
}

/// 预检与正式启动共用：plugin 实例要连库才能构造，这里只按类型声明，正式启动再注册实例。
fn app(runtime_config: RuntimeConfig) -> App {
    App::new()
        .runtime_config(runtime_config)
        .declare_plugin::<SecurityPlugin>()
        .declare_plugin::<SessionPlugin>()
        .declare_plugin::<AuthPlugin>()
        .declare_plugin::<FlyAccountPlugin>()
        .declare_plugin::<LivecellPlugin>()
}
