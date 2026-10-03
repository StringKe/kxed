//! 两个租户与四个账户。重复启动与多进程同时启动都只落一份：已存在的账户不重新哈希密码，
//! 也不覆盖运行期改过的安全戳与 TOTP 状态。

use kxed::plugins::livecell::fly::account::AccountError;
use kxed::plugins::livecell::fly::seaorm::account::{NewAccount, MIN_PASSWORD_CHARS};
use kxed::plugins::livecell::fly::seaorm::SeaOrmAccountService;

pub const SEED_PASSWORD_ENV: &str = "FLY_TENANT_SEED_PASSWORD";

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

pub async fn seed(accounts: &SeaOrmAccountService, password: &str) -> kxed::Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(format!(
            "{SEED_PASSWORD_ENV} must be at least {MIN_PASSWORD_CHARS} characters"
        )
        .into());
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
                    Err(AccountError::Conflict) => accounts
                        .find_user(username)
                        .await?
                        .ok_or("seed account vanished")?,
                    Err(error) => return Err(error.into()),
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
    use kxed::plugins::livecell::fly::account::{AccountLogin, AccountService};
    use kxed::plugins::livecell::fly::seaorm::account::{
        totp_code, PasswordParams, TotpKey, STEP_SECONDS,
    };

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
                let db = crate::db::connect("sqlite::memory:", 1).await.unwrap();
                let key = TotpKey::from_hex(TOTP_KEY).unwrap();
                let params = PasswordParams::new(8, 1, 1, None).unwrap();
                let accounts = SeaOrmAccountService::new(db, key, "kxed-fly-tenant")
                    .unwrap()
                    .password_params(params)
                    .unwrap();
                seed(&accounts, PASSWORD).await.unwrap();
                let alice = accounts.find_user("alice").await.unwrap();
                seed(&accounts, PASSWORD).await.unwrap();
                assert_eq!(accounts.find_user("alice").await.unwrap(), alice);
                assert!(seed(&accounts, "short").await.is_err());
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
