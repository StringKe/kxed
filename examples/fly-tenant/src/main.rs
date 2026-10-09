mod config;
mod db;
#[cfg(test)]
mod locales;
mod orders;
mod seed;

use config::FlyTenantConfig;
use kxed::audit::AuditConfig;
use kxed::plugins::auth::{AuthPlugin, SqlAuthStore};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::{self, Panel};
use kxed::plugins::livecell::sdui::notification_renderer;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, LivecellRuntime};
use kxed::plugins::seaorm::DatabaseConfig;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::{SessionPlugin, SqlSessionStore};
use kxed::prelude::*;
use kxed::{ConfigRepository, RuntimeConfig};
use std::sync::Arc;

const TOTP_ISSUER: &str = "kxed-fly-tenant";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let (database_config, tenant, runtime_config) = App::exit_on_config_error(load_config())?;
    // 可协商的语言写在 config/livecell.toml 的 `[i18n]`，目录必须覆盖其中每一种。
    // 不连库的 LivecellPlugin 直接注册，预检拿到实例，上传上限、语言目录与 CSP 在预检里判定。
    let livecell = LivecellPlugin::new()
        .catalog(fly::i18n::catalog()?.build())
        .notification_renderer(notification_renderer());
    let runtime = livecell.runtime();
    App::new()
        .runtime_config(runtime_config)
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugins_with(move |config| connect(config, database_config, tenant, runtime))
        .run()
        .await
}

async fn connect(
    config: ConfigRepository,
    database_config: Arc<DatabaseConfig>,
    tenant: Arc<FlyTenantConfig>,
    runtime: LivecellRuntime,
) -> kxed::Result<(SessionPlugin, AuthPlugin, FlyAccountPlugin)> {
    let database = db::open(&database_config).await?;

    let service = Arc::new(SeaOrmAccountService::new(
        database.clone(),
        tenant.totp_key(),
        TOTP_ISSUER,
    )?);
    seed::seed(&service, tenant.seed_password.expose_secret()).await?;
    drop(tenant);
    let actor_id = config.section::<AuditConfig>()?.actor_id_kind();
    SqlAuthStore::migrate(&database, actor_id).await?;
    let auth_store = SqlAuthStore::new(database.clone(), "fly-tenant").await?;
    SqlSessionStore::migrate(&database).await?;
    let sessions = SqlSessionStore::new(database.clone()).await?;

    let accounts = Arc::new(FlyAccounts::new(
        "/account",
        "/t/{tenant}/orders",
        service.clone(),
    )?);
    let orders = orders::Orders::new(database.clone(), service)?;
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .resource(move || orders.clone())
        .register(&runtime)?;
    let auth = AuthPlugin::new()
        .with_store(Arc::new(auth_store), accounts.clone())
        .with_sessions();
    Ok((
        SessionPlugin::sql(sessions),
        auth,
        FlyAccountPlugin::new(accounts),
    ))
}

/// 预检模式下这里的错误经 `App::exit_on_config_error` 打印报告并以 78 退出，不是以 1 退出的裸错误。
fn load_config() -> kxed::Result<(Arc<DatabaseConfig>, Arc<FlyTenantConfig>, RuntimeConfig)> {
    // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用按工作目录或 KXED_CONFIG_DIR 读取。
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .load()?;
    // `database` 归未注册的 SeaOrmPlugin，`fly_tenant` 只来自环境变量、整段缺失时预检不校验；两段都在这里读，缺了预检以 78 退出。
    // `database.url` 没有默认值：每个进程各开一个默认文件时，登录态、限流计数与订单会按进程分裂，而且不会报错。
    let database_config = repository.section::<DatabaseConfig>()?;
    let tenant = repository.section::<FlyTenantConfig>()?;
    Ok((
        database_config,
        tenant,
        RuntimeConfig::from_repository(repository)?,
    ))
}
