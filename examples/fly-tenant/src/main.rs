mod config;
mod db;
#[cfg(test)]
mod locales;
mod orders;
mod roles;
mod seed;

use config::FlyTenantConfig;
use kxed::config::ConfigRepository;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::{self, Panel};
use kxed::plugins::livecell::{
    FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin, LivecellPlugin, LivecellRuntime,
};
use kxed::plugins::seaorm::{DatabaseConfig, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::sync::Arc;

const TOTP_ISSUER: &str = "kxed-fly-tenant";

#[kxed::main]
async fn main() -> kxed::Result<()> {
    // 可协商的语言写在 config/livecell.toml 的 `[i18n]`，目录必须覆盖其中每一种。
    // 不连库的 LivecellPlugin 直接注册，预检拿到实例，上传上限、语言目录与 CSP 在预检里判定。
    let livecell = LivecellPlugin::new().catalog(fly::i18n::catalog()?.build());
    let runtime = livecell.runtime();
    App::new()
        // 配置根取编译期 crate 目录只为仓库内从任意目录启动，应用按工作目录或 KXED_CONFIG_DIR 读取。
        .config(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
        .plugin(SecurityPlugin::new())
        .plugin(livecell)
        .plugins_with(move |config| connect(config, runtime))
        .run()
        .await
}

/// `database.url` 没有默认值：每个进程各开一个默认文件时，登录态、限流计数与订单会按进程分裂，而且不会报错。
/// 闭包在服务进程与每条启动档命令里都执行，所以只连库与构造：迁移归 `SeaOrmPlugin`，命令进程不迁移，演示数据归 `seed` 命令。
async fn connect(
    config: ConfigRepository,
    runtime: LivecellRuntime,
) -> kxed::Result<(SeaOrmPlugin, FlyDatabaseAccountPlugin)> {
    let database = config.config::<DatabaseConfig>()?.connect().await?;
    let tenant = config.config::<FlyTenantConfig>()?;
    let service = Arc::new(SeaOrmAccountService::new(
        database.clone(),
        tenant.totp_key(),
        TOTP_ISSUER,
    )?);

    let accounts = Arc::new(FlyAccounts::new(
        "/account",
        "/t/{tenant}/orders",
        service.clone(),
    )?);
    let roles = roles::MemberRoles(service.clone());
    let orders = orders::Orders::new(database.clone(), service)?;
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .resource(move || orders.clone())
        .register(&runtime)?;
    Ok((
        SeaOrmPlugin::from_connection(database).migrate::<db::Migrator>(db::lock()),
        FlyAccountPlugin::database(accounts).with_access(roles),
    ))
}
