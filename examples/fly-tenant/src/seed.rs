//! 演示数据：两个业务租户、一个运维租户与五个账户，由 `DemoSeeder` 经账户管理面写入，`db seed` 执行它。重复执行与多个进程同时执行都只落一份：
//! 已存在的账户不重新哈希密码，也不覆盖运行期改过的安全戳与 TOTP 状态。

use crate::config::FlyTenantConfig;
use kxed::axum::http::Uri;
use kxed::net::Uid;
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::{FlyAdmin, USERNAME_TAKEN_CODE};
use kxed::plugins::notify::{Channels, Notification, Recipient};
use kxed::plugins::seaorm::{Seed, Seeder};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};

/// dave 的固定 TOTP 种子只用于演示与 `cargo xtask fly-cluster`，真实账户的密钥由 `begin_totp` 随机生成。
pub const DAVE_TOTP_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";

/// 运维租户只放运维人员，不承载业务数据；用户管理页只对这里的 `operator` 开放。租户名与 `Acme Corp` 一样是专名，菜单头上中英文界面都原样显示。
pub const OPERATIONS: &str = "ops";

pub const TENANTS: [(&str, &str); 3] = [
    ("acme", "Acme Corp"),
    ("globex", "Globex Inc"),
    (OPERATIONS, "Kxed Ops"),
];

/// （用户名, 显示名, 租户, 角色）。业务租户的角色只有 `admin` 与 `member`，订单规则据此判定；olivia 是运维租户的 `operator`。
pub const USERS: [(&str, &str, &str, &str); 5] = [
    ("alice", "Alice", "acme", "admin"),
    ("bob", "Bob", "acme", "member"),
    ("carol", "Carol", "globex", "admin"),
    ("dave", "Dave", "acme", "member"),
    ("olivia", "Olivia", OPERATIONS, crate::roles::OPERATOR),
];

/// 在 `main.rs` 用 `SeaOrmPlugin::seed::<DemoSeeder>()` 登记，迁移之后运行 `db seed`。
pub struct DemoSeeder;

impl Seeder for DemoSeeder {
    /// 账户管理面用自己的连接与事务，重复执行与并发执行由它收敛，所以这里不取 `seed.db()`：
    /// 取了就会先占住 SQLite 的写锁，管理面的写入排在后面等到超时。
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let ctx = seed.ctx();
        let config = ctx.config::<FlyTenantConfig>()?;
        let password = config.seed_password.as_ref().ok_or_else(|| {
            usage_error("db seed needs fly_tenant.seed_password: set KXED__FLY_TENANT__SEED_PASSWORD for this command")
        })?;
        let accounts = ctx.fly_accounts()?;
        demo_accounts(accounts.admin()?, password.expose_secret()).await?;
        let guard = ctx.default_guard()?;
        for (username, _, tenant, _) in USERS {
            if let Some(id) = accounts.admin()?.find_user_id(username).await? {
                welcome(ctx, Uid::of(&guard, &id.to_string()), tenant).await?;
            }
        }
        Ok(())
    }
}

/// 种子账户的第一条站内信，顶栏铃铛因此有一条未读。`db seed` 是命令进程、没有在线连接，所以只写站内信。
struct Welcome {
    tenant: &'static str,
}

impl Notification for Welcome {
    const NAME: &'static str = "fly_tenant.welcome";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    /// `db seed` 时不知道收件人的语言，所以存 `i18n/` 目录里的 key，通知中心打开时按读者的页面语言翻译。
    fn to_database(&self) -> Value {
        json!({
            "title_key": WELCOME_TITLE,
            "body_key": WELCOME_BODY,
            "url": format!("/t/{}/orders", self.tenant),
        })
    }
}

const WELCOME_TITLE: &str = "welcome-title";
const WELCOME_BODY: &str = "welcome-body";

/// 已经有站内信的账户不再发，重复执行 `db seed` 只落一条。
async fn welcome(ctx: &AppCtx, to: Uid, tenant: &'static str) -> Result<(), AppErr> {
    let first = CursorQuery::from_uri(&Uri::from_static("/?limit=1"))?;
    if !ctx.notifications(&to).page(&first).await?.data.is_empty() {
        return Ok(());
    }
    ctx.notify(&to, Welcome { tenant }).await?;
    Ok(())
}

/// 管理面的失败已经是带状态码的 `AppErr`，逐步 `?` 即可。账户都已存在时不会再哈希密码，所以长度先在这里核对。
pub async fn demo_accounts(accounts: FlyAdmin<'_>, password: &str) -> Result<(), AppErr> {
    let min_chars = accounts.min_password_chars();
    if password.chars().count() < min_chars {
        return Err(AppErr::unprocessable(format!(
            "the seed password must have at least {min_chars} characters"
        )));
    }
    for (id, name) in TENANTS {
        accounts.create_tenant(id, name).await?;
    }
    for (username, display_name, tenant, role) in USERS {
        let id = match accounts.find_user_id(username).await? {
            Some(id) => id,
            None => {
                let account = NewAccount {
                    username,
                    display_name,
                    password,
                };
                match accounts.create_user(account).await {
                    Ok(id) => {
                        if username == "dave" {
                            accounts.import_totp(id, DAVE_TOTP_SECRET).await?;
                        }
                        id
                    }
                    // 另一个进程同时创建了同名账户，用它的。
                    Err(error) if error.code() == Some(USERNAME_TAKEN_CODE) => {
                        accounts.require_user_id(username).await?
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        accounts.add_member_in_tenant(id, tenant, role).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::config::SecretString;
    use kxed::plugins::auth::{LoginStep, TOTP_STEP_SECONDS, TotpSecret};
    use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts};
    use kxed::plugins::seaorm::SeaOrmPlugin;
    use kxed::testing::PluginHarness;

    const PASSWORD: &str = "seed-password-for-unit-tests";
    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const APP_KEY: &str =
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw==";

    /// 欢迎站内信只存 key，中文读者看到中文目录里的标题与说明。
    #[test]
    fn the_welcome_notification_stores_catalog_keys_both_languages_translate() {
        use crate::i18n::MESSAGES;
        use kxed::plugins::livecell::Language;
        let body = Welcome { tenant: "acme" }.to_database();
        assert_eq!(body["title_key"], WELCOME_TITLE);
        assert_eq!(body["body_key"], WELCOME_BODY);
        assert_eq!(body["url"], "/t/acme/orders");
        let zh = Language::parse("zh-CN").unwrap();
        assert_eq!(MESSAGES.text(&zh, WELCOME_TITLE), "欢迎使用订单后台");
        assert_eq!(
            MESSAGES.text(&zh, WELCOME_BODY),
            "本租户的订单在「订单」菜单下"
        );
        let en = Language::default();
        assert_eq!(
            MESSAGES.text(&en, WELCOME_TITLE),
            "Welcome to the order back office"
        );
    }

    /// 重复播种不重复建号；dave 用演示种子算出的码通过两步验证，其余账户直接登录。
    #[test]
    fn seeding_twice_keeps_one_account_each_and_dave_needs_the_demo_code() {
        kxed::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let plugin = FlyAccountPlugin::seaorm(
                    "/account",
                    "/t/{tenant}/orders",
                    crate::db::account_tables(),
                )
                .unwrap();
                let mut running = PluginHarness::new()
                    .config_override("app.key", APP_KEY)
                    .config_override("database.url", "sqlite::memory:")
                    .config_override("fly.accounts.totp_key", TOTP_KEY)
                    .plugin(SeaOrmPlugin::new().migrate::<crate::db::Migrator>(crate::db::lock()))
                    .bundle(plugin)
                    .boot()
                    .await
                    .unwrap();
                let accounts = running.require_state::<FlyAccounts>().unwrap();
                let admin = accounts.admin().unwrap();
                demo_accounts(admin, PASSWORD).await.unwrap();
                let alice = admin.find_user_id("alice").await.unwrap();
                demo_accounts(admin, PASSWORD).await.unwrap();
                assert_eq!(admin.find_user_id("alice").await.unwrap(), alice);
                assert!(demo_accounts(admin, "short").await.is_err());
                for (username, _, tenant, role) in USERS {
                    let id = admin.find_user_id(username).await.unwrap().unwrap();
                    assert_eq!(
                        admin
                            .find_role_in_tenant(id, tenant)
                            .await
                            .unwrap()
                            .as_deref(),
                        Some(role)
                    );
                }
                let two_factor = running.app().fly_two_factor().unwrap();
                assert!(matches!(
                    two_factor
                        .login("alice", SecretString::from(PASSWORD), None)
                        .await,
                    Ok(LoginStep::Authenticated(_))
                ));
                let LoginStep::Challenge(challenge) = two_factor
                    .login("dave", SecretString::from(PASSWORD), None)
                    .await
                    .unwrap()
                else {
                    panic!("dave must be given a two-factor challenge");
                };
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64;
                let secret = TotpSecret::from_bytes(DAVE_TOTP_SECRET).unwrap();
                let code = secret.code(now.div_euclid(TOTP_STEP_SECONDS));
                assert!(two_factor.verify(&challenge, &code).await.is_ok());
                running.shutdown().await.unwrap();
            });
    }
}
