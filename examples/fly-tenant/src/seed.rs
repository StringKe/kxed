//! 两个租户与四个账户。重复启动与多进程同时启动都只落一份：插入全部 `INSERT OR IGNORE`，
//! 已存在的账户不重新哈希密码，也不覆盖运行期改过的安全戳与 TOTP 状态。

use crate::accounts::{hash_blocking, MIN_PASSWORD_CHARS};
use crate::db::{self, Db};
use crate::secrets::SecretBox;

pub const SEED_PASSWORD_ENV: &str = "FLY_TENANT_SEED_PASSWORD";

/// dave 的固定 TOTP 种子只用于演示与 `cargo xtask fly-cluster`，真实账户的密钥由 `begin_totp` 随机生成。
pub const DAVE_TOTP_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";

pub const TENANTS: [(&str, &str); 2] = [("acme", "Acme Corp"), ("globex", "Globex Inc")];

struct SeedUser {
    id: i64,
    username: &'static str,
    display_name: &'static str,
    tenant: &'static str,
    role: &'static str,
    totp: bool,
}

const USERS: [SeedUser; 4] = [
    SeedUser {
        id: 1001,
        username: "alice",
        display_name: "Alice",
        tenant: "acme",
        role: "admin",
        totp: false,
    },
    SeedUser {
        id: 1002,
        username: "bob",
        display_name: "Bob",
        tenant: "acme",
        role: "member",
        totp: false,
    },
    SeedUser {
        id: 1003,
        username: "carol",
        display_name: "Carol",
        tenant: "globex",
        role: "admin",
        totp: false,
    },
    SeedUser {
        id: 1004,
        username: "dave",
        display_name: "Dave",
        tenant: "acme",
        role: "member",
        totp: true,
    },
];

pub async fn seed(db: &Db, password: &str, secrets: &SecretBox) -> kxed::Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(format!(
            "{SEED_PASSWORD_ENV} must be at least {MIN_PASSWORD_CHARS} characters"
        )
        .into());
    }
    for (id, name) in TENANTS {
        db::execute(
            db,
            "INSERT OR IGNORE INTO fly_tenants (id, name) VALUES (?, ?)",
            vec![id.into(), name.into()],
        )
        .await?;
    }
    for user in &USERS {
        let exists = db::one(
            db,
            "SELECT 1 AS present FROM fly_users WHERE id = ?",
            vec![user.id.into()],
        )
        .await?
        .is_some();
        if !exists {
            let owned = password.to_owned();
            let hash = kxed::tokio::task::spawn_blocking(move || hash_blocking(&owned))
                .await?
                .map_err(|error| error.to_string())?;
            let stamp = db::new_stamp().ok_or("system randomness unavailable")?;
            let secret = if user.totp {
                let sealed = secrets.seal(user.id, DAVE_TOTP_SECRET);
                Some(sealed.ok_or("system randomness unavailable")?)
            } else {
                None
            };
            db::execute(
                db,
                "INSERT OR IGNORE INTO fly_users (id, username, display_name, password_hash, stamp, totp_secret) VALUES (?, ?, ?, ?, ?, ?)",
                vec![user.id.into(), user.username.into(), user.display_name.into(), hash.into(), stamp.into(), secret.into()],
            )
            .await?;
        }
        db::execute(
            db,
            "INSERT OR IGNORE INTO fly_memberships (user_id, tenant_id, role) VALUES (?, ?, ?)",
            vec![user.id.into(), user.tenant.into(), user.role.into()],
        )
        .await?;
    }
    Ok(())
}
