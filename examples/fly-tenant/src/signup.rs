//! 自助注册：没有登录者的 JSON 接口，用不带调用者的 `admin()` 只开户，不加入任何租户。匿名访客加进已有租户等于公开这个租户的数据，
//! 新账户由租户管理员经 `invite` 接口加入；按来源限流，路径登记在 `config/auth.toml` 的 `anonymous_paths`。

use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::{AppCtxLivecell, FlyAccounts};
use kxed::plugins::security::{AppCtxRateLimiter, RateLimiter, RateQuota};
use kxed::prelude::*;

pub const ROUTE: &str = "/api/signup";

/// 每个来源（IPv4 地址或 IPv6 /64）每分钟补 1 次、最多攒 3 次，用户名被占用与密码太短也计数。
static SIGNUP_QUOTA: RateQuota = RateQuota::per_minute("fly-signup", 1, 3);

#[derive(Deserialize)]
pub struct Signup {
    pub username: String,
    pub password: String,
}

/// 成功 201 返回账户 id；用户名被占用 409 `username_taken`，密码太短 422 `password_too_short`，超限 429 `rate_limited`。
pub async fn signup(
    ctx: AppCtx,
    source: ClientIp,
    Json(signup): Json<Signup>,
) -> Result<(StatusCode, String), AppErr> {
    let accounts = ctx.fly_accounts()?;
    let limiter = ctx.rate_limiter()?;
    let key = source.bucket().to_string();
    let id = register(&accounts, &limiter, &key, &signup).await?;
    Ok((StatusCode::CREATED, id.to_string()))
}

pub async fn register(
    accounts: &FlyAccounts,
    limiter: &RateLimiter,
    source: &str,
    signup: &Signup,
) -> Result<i64, AppErr> {
    limiter.check(&SIGNUP_QUOTA, source).await?;
    let admin = accounts.admin()?;
    let account = NewAccount {
        username: &signup.username,
        display_name: &signup.username,
        password: &signup.password,
    };
    admin.create_user(account).await
}

#[cfg(test)]
mod tests {
    use super::{register, Signup};
    use crate::db;
    use crate::roles::Roles;
    use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, Viewer};
    use kxed::plugins::seaorm::SeaOrmPlugin;
    use kxed::plugins::security::RateLimiter;
    use kxed::prelude::*;
    use kxed::testing::PluginHarness;

    const TOTP_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn signup(username: &str) -> Signup {
        Signup {
            username: username.to_owned(),
            password: "signup-test-password".to_owned(),
        }
    }

    #[test]
    fn a_visitor_signs_up_without_joining_any_tenant_until_the_source_runs_out_of_quota() {
        let directory = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("fly.sqlite").display()
        );
        let plugin = FlyAccountPlugin::seaorm("/account", "/t/{tenant}/orders").unwrap();
        let harness = PluginHarness::new()
            .config_override("database.url", url.as_str())
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(SeaOrmPlugin::new().migrate::<db::Migrator>(db::lock()))
            .plugin(plugin.with_roles::<Roles>());
        let runtime = kxed::tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut running = harness.boot().await.unwrap();
            let accounts = running.require_state::<FlyAccounts>().unwrap();
            let admin = accounts.admin().unwrap();
            admin.create_tenant("acme", "Acme Corp").await.unwrap();
            let limiter = RateLimiter::process_local();

            let erin = register(&accounts, &limiter, "203.0.113.7", &signup("erin")).await;
            let viewer = Viewer::authenticated(erin.unwrap().to_string())
                .with_guard("user")
                .with_tenant("acme");
            assert_eq!(accounts.member_role_of(&viewer).await.unwrap(), None);
            for _ in 0..2 {
                let taken = register(&accounts, &limiter, "203.0.113.7", &signup("erin")).await;
                assert_eq!(taken.unwrap_err().status(), StatusCode::CONFLICT);
            }
            let limited = register(&accounts, &limiter, "203.0.113.7", &signup("frank")).await;
            assert_eq!(limited.unwrap_err().status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(admin.find_user_id("frank").await.unwrap(), None);
            // 用户名带控制字符或零宽字符时 422，不建账户。
            for bad in ["bell\u{7}", "zero\u{200b}width"] {
                let refused = register(&accounts, &limiter, "192.0.2.9", &signup(bad)).await;
                assert_eq!(
                    refused.unwrap_err().status(),
                    StatusCode::UNPROCESSABLE_ENTITY
                );
                assert_eq!(admin.find_user_id(bad).await.unwrap(), None);
            }
            // 额度按来源计，另一个来源不受影响。
            let other = register(&accounts, &limiter, "198.51.100.4", &signup("frank")).await;
            assert!(
                other.is_ok(),
                "{:?}",
                other.err().map(|error| error.status())
            );
            running.shutdown().await.unwrap();
        });
    }
}
