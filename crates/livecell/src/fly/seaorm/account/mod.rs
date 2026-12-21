//! Fly 账户表名契约与密码/TOTP 基础原语再导出。
//! 底层 SQL 存储已统一收口至 `kxed::plugins::identity` 四表身份内核，本包仅保留无状态 UI 壳与 trait/表名契约。

pub mod tables;

pub use crate::fly::account::primitives::{
    totp_code, PasswordHasher, PasswordParams, TotpSealer, MIN_PASSWORD_CHARS, STEP_SECONDS,
};
pub use tables::{AccountTables, AccountTablesError};
