mod db;
mod orders;
mod seed;
mod sessions;

use kxed::audit::ActorIdKind;
use kxed::plugins::auth::{AuthPlugin, SqlAuthStore};
use kxed::plugins::livecell::fly::seaorm::account::TotpKey;
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;
use kxed::plugins::livecell::fly::Panel;
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin};
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;
use kxed::RuntimeConfig;
use std::sync::Arc;

const DATABASE_URL_ENV: &str = "FLY_TENANT_DATABASE_URL";
const TOTP_KEY_ENV: &str = "FLY_TENANT_TOTP_KEY";
const TOTP_ISSUER: &str = "kxed-fly-tenant";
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
    let totp_key = std::env::var(TOTP_KEY_ENV).map_err(|_| {
        format!("set {TOTP_KEY_ENV} to 64 hexadecimal characters shared by every process")
    })?;
    let totp_key =
        TotpKey::from_hex(&totp_key).map_err(|error| format!("{TOTP_KEY_ENV}: {error}"))?;
    let database = db::connect(&url, DATABASE_CONNECTIONS).await?;
    let service = Arc::new(SeaOrmAccountService::new(
        database.clone(),
        totp_key,
        TOTP_ISSUER,
    )?);
    seed::seed(&service, &seed_password).await?;
    drop(seed_password);
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt).await?;
    let auth_store = SqlAuthStore::new(database.clone(), "fly-tenant").await?;

    let accounts = Arc::new(FlyAccounts::new(
        "/account",
        "/t/{tenant}/orders",
        service.clone(),
    )?);
    let orders = orders::Orders::new(database.clone(), service);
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
