mod accounts;
mod db;
mod orders;
mod secrets;
mod seed;
mod sessions;
mod totp;

use accounts::TenantAccounts;
use kxed::audit::ActorIdKind;
use kxed::plugins::auth::{AuthPlugin, SqlAuthStore};
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use secrets::SecretBox;
use std::sync::Arc;

const DATABASE_URL_ENV: &str = "FLY_TENANT_DATABASE_URL";
const DATABASE_CONNECTIONS: u32 = 8;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    // 未声明的路径默认要求登录；账户路由自己校验会话，登录与二次验证入口必须匿名可达。
    let repository = ConfigLoader::new()
        .with_override("auth.anonymous_paths", ["/account"])?
        .load()?;
    let runtime_config = RuntimeConfig::from_repository(repository)?;

    // 必须显式提供：每个进程各开一个默认文件，登录态、限流计数与订单就会按进程分裂，而且不会报错。
    let url = std::env::var(DATABASE_URL_ENV)
        .map_err(|_| format!("set {DATABASE_URL_ENV} to a SQLite URL that every process opens"))?;
    let seed_password = std::env::var(seed::SEED_PASSWORD_ENV).map_err(|_| {
        format!(
            "set {} to the password of the seeded accounts",
            seed::SEED_PASSWORD_ENV
        )
    })?;
    // 各进程的密钥不一致时，一个进程写入的 TOTP 密钥另一个进程解不开，因此同样没有默认值。
    let totp_key = std::env::var(secrets::TOTP_KEY_ENV).map_err(|_| {
        format!(
            "set {} to 64 hexadecimal characters shared by every process",
            secrets::TOTP_KEY_ENV
        )
    })?;
    let secrets = SecretBox::from_hex(&totp_key)?;
    let database = db::connect(&url, DATABASE_CONNECTIONS).await?;
    seed::seed(&database, &seed_password, &secrets).await?;
    drop(seed_password);
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt).await?;
    let auth_store = SqlAuthStore::new(database.clone(), "fly-tenant").await?;

    let service = Arc::new(TenantAccounts::new(database.clone(), secrets)?);
    let accounts = Arc::new(FlyAccounts::new("/account", "/t/{tenant}/orders", service)?);
    let orders = orders::Orders::new(database.clone());
    let plugin = LivecellPlugin::new();
    Panel::new("admin", "/t/{tenant}", accounts.clone())
        .tenant_parameter("tenant")
        .resource(move || orders.clone())
        .register(&plugin.runtime())?;

    App::new()
        .runtime_config(runtime_config)
        .plugin(SessionPlugin::with_backend(sessions::SqliteSessions::new(
            database,
        )))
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
