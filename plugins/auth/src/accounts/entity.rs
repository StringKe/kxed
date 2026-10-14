//! 账户表与恢复码表。用户名列用定长字符串：MySQL 的唯一索引不接受 TEXT。

/// `kxed_users`：subject 是十进制的 `id`，与 `audit.actor_id_type` 缺省的 `bigint` 一致。
pub mod users {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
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

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// `kxed_user_recovery_codes`：每行一条 `hash_recovery_code` 摘要，用掉即删。
pub mod user_recovery_codes {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_user_recovery_codes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        #[sea_orm(indexed)]
        pub user_id: i64,
        #[sea_orm(column_type = "Text")]
        pub code_hash: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}
