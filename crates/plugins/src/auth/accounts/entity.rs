//! 账户表与恢复码表。用户名列用定长字符串：MySQL 的唯一索引不接受 TEXT。

/// `kxed_users`：subject 是十进制的 `id`，与 `audit.actor_id_type` 缺省的 `bigint` 一致。
pub mod users {
    use sea_orm::entity::prelude::*;
    use std::fmt;

    #[derive(Clone, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_users")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(unique, column_type = "String(StringLen::N(191))")]
        pub username: String,
        #[sea_orm(column_type = "Text")]
        pub password_hash: String,
        /// 改密时换新；token 记下签发时的值，不一致即失效。
        pub security_stamp: String,
        pub disabled: bool,
        /// `Crypto` 加密后的 TOTP 密钥，没启用时为空。
        #[sea_orm(column_type = "Text", nullable)]
        pub totp_secret: Option<String>,
        pub totp_last_step: i64,
    }

    impl fmt::Debug for Model {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Model")
                .field("id", &self.id)
                .field("username", &self.username)
                .field("password_hash", &"[REDACTED]")
                .field("security_stamp", &"[REDACTED]")
                .field("disabled", &self.disabled)
                .field("totp_secret", &self.totp_secret.as_ref().map(|_| "[REDACTED]"))
                .field("totp_last_step", &self.totp_last_step)
                .finish()
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// `kxed_user_recovery_codes`：每行一条 `hash_recovery_code` 摘要，用掉即删。
pub mod user_recovery_codes {
    use sea_orm::entity::prelude::*;
    use std::fmt;

    #[derive(Clone, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_user_recovery_codes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(indexed)]
        pub user_id: i64,
        #[sea_orm(column_type = "Text")]
        pub code_hash: String,
    }

    impl fmt::Debug for Model {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Model")
                .field("id", &self.id)
                .field("user_id", &self.user_id)
                .field("code_hash", &"[REDACTED]")
                .finish()
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[cfg(test)]
mod tests {
    use super::{user_recovery_codes, users};

    #[test]
    fn auth_account_models_redact_sensitive_fields_in_debug() {
        let user = users::Model {
            id: 7,
            username: "bob".to_owned(),
            password_hash: "argon2-secret-hash".to_owned(),
            security_stamp: "stamp-secret-value".to_owned(),
            disabled: false,
            totp_secret: Some("encrypted-totp-secret".to_owned()),
            totp_last_step: 42,
        };
        let rendered = format!("{user:?}");
        assert!(rendered.contains("bob"), "{rendered}");
        assert!(!rendered.contains("argon2-secret-hash"), "{rendered}");
        assert!(!rendered.contains("stamp-secret-value"), "{rendered}");
        assert!(!rendered.contains("encrypted-totp-secret"), "{rendered}");

        let code = user_recovery_codes::Model {
            id: 1,
            user_id: 7,
            code_hash: "recovery-hash-secret".to_owned(),
        };
        let code_rendered = format!("{code:?}");
        assert!(!code_rendered.contains("recovery-hash-secret"), "{code_rendered}");
    }
}
