//! 演示数据：两个租户与四个账户，由 `seed` 命令经账户管理面写入。重复执行与多个进程同时执行都只落一份：
//! 已存在的账户不重新哈希密码，也不覆盖运行期改过的安全戳与 TOTP 状态。

use crate::config::FlyTenantConfig;
use kxed::command::Record;
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::{FlyAccounts, FlyAdmin, USERNAME_TAKEN_CODE};
use kxed::plugins::seaorm::{DatabaseCapability, SeaOrmMigrations};
use kxed::prelude::*;

/// dave 的固定 TOTP 种子只用于演示与 `cargo xtask fly-cluster`，真实账户的密钥由 `begin_totp` 随机生成。
pub const DAVE_TOTP_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";

pub const TENANTS: [(&str, &str); 2] = [("acme", "Acme Corp"), ("globex", "Globex Inc")];

/// （用户名, 显示名, 租户, 角色）。角色只有 `admin` 与 `member`，订单规则据此判定。
pub const USERS: [(&str, &str, &str, &str); 4] = [
    ("alice", "Alice", "acme", "admin"),
    ("bob", "Bob", "acme", "member"),
    ("carol", "Carol", "globex", "admin"),
    ("dave", "Dave", "acme", "member"),
];

/// 新库上一条命令就能登录：命令进程不自动迁移，这里先执行待执行迁移再写数据。
#[derive(Command)]
#[command(
    name = "seed",
    about = "Apply pending migrations, then write the demo tenants and accounts"
)]
pub struct Seed {}

impl Command for Seed {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let config = ctx.config::<FlyTenantConfig>()?;
        let password = config.seed_password.as_ref().ok_or_else(|| {
            usage_error("seed needs fly_tenant.seed_password: set KXED__FLY_TENANT__SEED_PASSWORD for this command")
        })?;
        // 内存库上写进去的账户随命令进程一起消失，与 `migrate`、`fly` 命令同样拒绝。
        DatabaseCapability::require_shared(ctx)?;
        ctx.require_state::<SeaOrmMigrations>()?.up(None).await?;
        let accounts = ctx.require_state::<FlyAccounts>()?;
        seed(accounts.require_admin()?, password.expose_secret()).await?;
        Ok(Record::new()
            .field("tenants", TENANTS.len())
            .field("accounts", USERS.len())
            .into())
    }
}

/// 管理面的失败已经是带状态码的 `AppErr`，逐步 `?` 即可。账户都已存在时不会再哈希密码，所以长度先在这里核对。
pub async fn seed(accounts: FlyAdmin<'_>, password: &str) -> Result<(), AppErr> {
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
        let id = match accounts.find_user(username).await? {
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
                        accounts.require_user(username).await?
                    }
                    Err(error) => return Err(error),
                }
            }
        };
        accounts.add_member(id, tenant, role).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed::plugins::livecell::fly::account::{AccountAdminRef, AccountLogin, AccountService};
    use kxed::plugins::livecell::fly::seaorm::account::{
        totp_code, PasswordParams, TotpKey, STEP_SECONDS,
    };
    use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;

    const PASSWORD: &str = "seed-password-for-unit-tests";
    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    /// 重复播种不重复建号；dave 用演示种子算出的码通过二次验证，其余账户直接登录。
    #[test]
    fn seeding_twice_keeps_one_account_each_and_dave_needs_the_demo_code() {
        kxed::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let db = crate::db::memory().await;
                let key = TotpKey::from_hex(TOTP_KEY).unwrap();
                let params = PasswordParams::new(8, 1, 1, None).unwrap();
                let accounts = SeaOrmAccountService::new(db, key, "kxed-fly-tenant")
                    .unwrap()
                    .password_params(params)
                    .unwrap();
                let admin = FlyAdmin::from(AccountAdminRef::new(&accounts));
                seed(admin, PASSWORD).await.unwrap();
                let alice = accounts.find_user("alice").await.unwrap();
                seed(admin, PASSWORD).await.unwrap();
                assert_eq!(accounts.find_user("alice").await.unwrap(), alice);
                assert!(seed(admin, "short").await.is_err());
                for (username, _, tenant, role) in USERS {
                    let id = accounts.find_user(username).await.unwrap().unwrap();
                    assert_eq!(
                        accounts.role(id, tenant).await.unwrap().as_deref(),
                        Some(role)
                    );
                }
                assert!(matches!(
                    accounts.login("alice", PASSWORD, None).await,
                    Ok(AccountLogin::Authenticated(_))
                ));
                let AccountLogin::Challenge(challenge) =
                    accounts.login("dave", PASSWORD, None).await.unwrap()
                else {
                    panic!("dave must be challenged for a second factor");
                };
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64;
                let code = totp_code(DAVE_TOTP_SECRET, now.div_euclid(STEP_SECONDS));
                assert!(accounts.challenge(&challenge, &code).await.is_ok());
            });
    }
}
