//! 参考账户 service 的五张表。键列用定长字符串：MySQL 的主键与唯一索引不接受 TEXT。

pub mod user {
    use sea_orm::entity::prelude::*;
    use std::fmt;

    #[derive(Clone, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_users")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(unique, column_type = "String(StringLen::N(191))")]
        pub username: String,
        pub display_name: String,
        #[sea_orm(column_type = "Text")]
        pub password_hash: String,
        pub stamp: String,
        pub disabled: bool,
        #[sea_orm(default_value = false)]
        pub must_change_password: bool,
        pub challenge_failures: i64,
        pub challenge_window: i64,
        #[sea_orm(column_type = "Text", nullable)]
        pub totp_secret: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub totp_pending: Option<String>,
        pub totp_pending_expires: i64,
        pub totp_last_step: i64,
    }

    impl fmt::Debug for Model {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Model")
                .field("id", &self.id)
                .field("username", &self.username)
                .field("display_name", &self.display_name)
                .field("password_hash", &"[REDACTED]")
                .field("stamp", &"[REDACTED]")
                .field("disabled", &self.disabled)
                .field("must_change_password", &self.must_change_password)
                .field("challenge_failures", &self.challenge_failures)
                .field("challenge_window", &self.challenge_window)
                .field("totp_secret", &self.totp_secret.as_ref().map(|_| "[REDACTED]"))
                .field(
                    "totp_pending",
                    &self.totp_pending.as_ref().map(|_| "[REDACTED]"),
                )
                .field("totp_pending_expires", &self.totp_pending_expires)
                .field("totp_last_step", &self.totp_last_step)
                .finish()
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod tenant {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_tenants")]
    pub struct Model {
        #[sea_orm(
            primary_key,
            auto_increment = false,
            column_type = "String(StringLen::N(191))"
        )]
        pub id: String,
        pub name: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod membership {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_memberships")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: i64,
        #[sea_orm(
            primary_key,
            auto_increment = false,
            column_type = "String(StringLen::N(191))"
        )]
        pub tenant_id: String,
        pub role: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod login_limit {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_login_limits")]
    pub struct Model {
        #[sea_orm(
            primary_key,
            auto_increment = false,
            column_type = "String(StringLen::N(191))"
        )]
        pub bucket: String,
        pub failures: i64,
        #[sea_orm(indexed)]
        pub window_start: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod recovery_code {
    use sea_orm::entity::prelude::*;
    use std::fmt;

    #[derive(Clone, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_recovery_codes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(indexed)]
        pub user_id: i64,
        pub salt: String,
        pub code_hash: String,
        pub pending: bool,
    }

    impl fmt::Debug for Model {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Model")
                .field("id", &self.id)
                .field("user_id", &self.user_id)
                .field("salt", &"[REDACTED]")
                .field("code_hash", &"[REDACTED]")
                .field("pending", &self.pending)
                .finish()
        }
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[cfg(test)]
mod tests {
    use super::{recovery_code, user};

    #[test]
    fn account_models_redact_sensitive_fields_in_debug() {
        let u = user::Model {
            id: 1,
            username: "admin".to_owned(),
            display_name: "Admin".to_owned(),
            password_hash: "argon2id-secret-hash".to_owned(),
            stamp: "security-stamp-secret".to_owned(),
            disabled: false,
            must_change_password: false,
            challenge_failures: 0,
            challenge_window: 0,
            totp_secret: Some("totp-secret-value".to_owned()),
            totp_pending: Some("totp-pending-value".to_owned()),
            totp_pending_expires: 0,
            totp_last_step: 0,
        };
        let rendered = format!("{u:?}");
        assert!(rendered.contains("admin"), "{rendered}");
        assert!(!rendered.contains("argon2id-secret-hash"), "{rendered}");
        assert!(!rendered.contains("security-stamp-secret"), "{rendered}");
        assert!(!rendered.contains("totp-secret-value"), "{rendered}");
        assert!(!rendered.contains("totp-pending-value"), "{rendered}");

        let rc = recovery_code::Model {
            id: 1,
            user_id: 1,
            salt: "salt-secret".to_owned(),
            code_hash: "code-hash-secret".to_owned(),
            pending: false,
        };
        let rc_rendered = format!("{rc:?}");
        assert!(!rc_rendered.contains("salt-secret"), "{rc_rendered}");
        assert!(!rc_rendered.contains("code-hash-secret"), "{rc_rendered}");
    }
}
