//! `AccountService` 的可选 SeaORM 脚手架实现，覆盖 SQLite、PostgreSQL、MySQL 与 TiDB。
//! 所有计数、一次性码与安全戳都用带条件的单条 UPDATE 或 DELETE 原子推进，多个进程共用同一个库时不会各自放行同一次尝试。
//! 表名完全由调用方经 [`AccountTables`] 显式注入，不存在默认表名或 `fly_*` 硬编码兜底。

mod admin;
mod enroll;
mod identity;
mod limits;
mod login;
mod member_list;
mod members;
mod migration;
mod pages;
mod profile;
mod rekey;
mod roster;
mod service;
mod sorting;
pub mod tables;
mod tenants;
mod username;

pub use crate::fly::account::primitives::{
    totp_code, PasswordHasher, PasswordParams, TotpSealer, MIN_PASSWORD_CHARS, STEP_SECONDS,
};
pub use limits::{
    MAX_ACCOUNT_FAILURES, MAX_CHALLENGE_FAILURES, MAX_PAIR_FAILURES, MAX_SOURCE_FAILURES,
};
pub use tables::{AccountTables, AccountTablesError};

use super::error::log_cause;
use crate::fly::account::{
    AccountError, GuardBinding, MembershipChange, MembershipSyncHook, SecurityStamp,
};
use crate::sdui::{Viewer, WarnWindow};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tables::{decode_row, UserCol, UserRow};

/// 失败计数的窗口。窗口过后计数从头开始。
pub const FAILURE_WINDOW_SECONDS: i64 = 300;
/// 待启用的 TOTP 密钥只在这段时间内可以确认，过期后要重新开始启用。
pub const TOTP_ENROLLMENT_SECONDS: i64 = 600;

pub struct SeaOrmAccountService {
    db: DatabaseConnection,
    tables: AccountTables,
    passwords: PasswordHasher,
    sealer: Arc<dyn TotpSealer>,
    issuer: String,
    /// 满额 warn 的触发次数由攻击者控制，按调用点每窗口只写一条，省略次数随下一条带出。
    account_saturated_warnings: WarnWindow,
    challenge_saturated_warnings: WarnWindow,
    /// `delete_user_within` 比对用的账户表身份。调用方事务可能占着池里唯一的连接（内存 SQLite）或池已占满，所以不在比对时另取连接。
    table: OnceLock<Option<String>>,
    /// `FlyAccounts` 在 start 时经 `AccountService::set_guard` 绑定，停机与回滚时经 `clear_guard` 撤回。
    guard: GuardBinding,
    /// 开启后管理员开户或重置密码时自动置位 `must_change_password = true`。
    force_password_change_on_reset: bool,
    /// 可选成员角色变更同步钩子（例如桥接 Cedar `EntityStore`）。
    membership_hook: Option<Arc<dyn MembershipSyncHook>>,
}

impl SeaOrmAccountService {
    /// `issuer` 是验证器 App 里显示的服务名，`tables` 是显式声明的 5 张表名。
    /// 构造时查一次账户表所在库的身份，库不可达返回 `Unavailable`。
    pub async fn new(
        db: DatabaseConnection,
        sealer: impl TotpSealer,
        issuer: impl Into<String>,
        tables: AccountTables,
    ) -> Result<Self, AccountError> {
        let service = Self {
            db,
            tables,
            passwords: PasswordHasher::new(),
            sealer: Arc::new(sealer),
            issuer: issuer.into(),
            account_saturated_warnings: WarnWindow::default(),
            challenge_saturated_warnings: WarnWindow::default(),
            table: OnceLock::new(),
            guard: GuardBinding::default(),
            force_password_change_on_reset: false,
            membership_hook: None,
        };
        service.table_identity().await?;
        Ok(service)
    }

    /// 返回该服务绑定的 5 张表名配置。
    pub fn tables(&self) -> &AccountTables {
        &self.tables
    }

    /// 新哈希使用的 argon2 参数，默认 `Params::default()`。已有哈希按各自记录的参数校验，登录成功时升级到这组参数。
    /// 只记下参数，不做 argon2 运算。
    pub fn with_password_params(mut self, params: PasswordParams) -> Self {
        self.passwords = self.passwords.with_params(params);
        self
    }

    /// 同时进行的密码哈希与校验个数，缺省取可用核数（至少 1、至多 8），0 按 1 计。每个运算在阻塞线程上占 `m_cost` 的内存；
    /// 名额满时登录、改密与开户直接返回 `AccountError::Unavailable`，不排队。
    pub fn with_password_concurrency(mut self, concurrency: usize) -> Self {
        self.passwords = self.passwords.with_concurrency(concurrency);
        self
    }

    /// 开启后管理面开户（`create_user`）与重置密码（`set_password`）自动置位 `must_change_password`，用户自助改密后自动清零。
    pub fn with_force_password_change_on_reset(mut self, enabled: bool) -> Self {
        self.force_password_change_on_reset = enabled;
        self
    }

    /// 设置新密码最短字符数（缺省 [`MIN_PASSWORD_CHARS`]，即 12；传入 0 按 1 计）。
    pub fn with_min_password_chars(mut self, min_chars: usize) -> Self {
        self.passwords = self.passwords.with_min_chars(min_chars);
        self
    }

    /// 挂载成员角色变更同步钩子（在 `provision_tenant` / `add_member` / `update_member` / `remove_member` / `delete_user` 提交后触发）。
    pub fn with_membership_hook(mut self, hook: Arc<dyn MembershipSyncHook>) -> Self {
        self.membership_hook = Some(hook);
        self
    }

    pub(super) async fn notify_membership(&self, change: MembershipChange) {
        if let Some(hook) = &self.membership_hook {
            hook.on_change(change).await;
        }
    }

    pub(super) async fn find_user_row(&self, id: i64) -> Result<Option<UserRow>, AccountError> {
        let query = Query::select()
            .columns(UserCol::ALL)
            .from(self.tables.users_iden())
            .and_where(Expr::col(UserCol::Id).eq(id))
            .to_owned();
        self.db
            .query_one(&query)
            .await
            .map_err(unavailable)?
            .map(decode_row)
            .transpose()
            .map_err(unavailable)
    }

    async fn user(&self, id: i64) -> Result<UserRow, AccountError> {
        self.find_user_row(id).await?.ok_or(AccountError::NotFound)
    }

    pub(super) async fn active_user(&self, id: i64) -> Result<UserRow, AccountError> {
        let found = self.user(id).await?;
        if found.disabled {
            return Err(AccountError::Denied);
        }
        Ok(found)
    }

    /// 解不开说明密钥配置与写入时不一致，按存储不可用处理。
    fn open_secret(&self, id: i64, sealed: &str) -> Result<Vec<u8>, AccountError> {
        self.sealer.open(id, sealed).ok_or_else(|| {
            if let Some(suppressed) = UNDECRYPTABLE_SECRETS.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    user = id,
                    suppressed,
                    "stored TOTP secret could not be decrypted"
                );
            }
            AccountError::Unavailable
        })
    }
}

/// 库故障或密钥配置错误时每次登录请求都会走到这里，逐条 warn 会让日志量随请求速率增长。
static STORE_FAILURES: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);
static UNDECRYPTABLE_SECRETS: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

fn unavailable(error: DbErr) -> AccountError {
    if let Some(suppressed) = STORE_FAILURES.admit() {
        warn_store_failure(&error, suppressed);
    }
    AccountError::Unavailable
}

pub(super) fn warn_store_failure(error: &DbErr, suppressed: u64) {
    let (kind, code) = log_cause(error);
    tracing::warn!(
        target: "kxed::livecell",
        kind,
        code = code.as_deref(),
        hint = schema_hint(code.as_deref()),
        suppressed,
        "account store query failed"
    );
}

/// 缺表与缺列的 SQLSTATE（PostgreSQL 42P01 与 42703、MySQL 42S02 与 42S22）：库的结构落后于代码，运维要做的是执行迁移。
/// SQLite 的这两类错误没有专用错误码，不在这里判定。
fn schema_hint(code: Option<&str>) -> Option<&'static str> {
    matches!(code, Some("42P01" | "42703" | "42S02" | "42S22")).then_some(
        "a Fly account table or column is missing; run the migrations of SeaOrmAccountService::migrations(tables) (migrate up)",
    )
}

impl SeaOrmAccountService {
    /// 两套账户表的 id 都是整数，别的 guard 下同一个数字是另一个人：绑定了 guard 时只认这个 guard 的 viewer。
    fn user_id(&self, viewer: &Viewer) -> Result<i64, AccountError> {
        self.guard.account_id_of(viewer)
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

fn new_stamp() -> Result<String, AccountError> {
    SecurityStamp::generate()
}
