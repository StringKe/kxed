use super::sort::parse_id_cursor;
pub use super::sort::{
    MemberListSort, MemberSortColumn, TenantListSort, TenantSortColumn, UserListSort,
    UserSortColumn,
};
use super::{AccountError, AccountIdentifier, AccountTenant, DEFAULT_TENANT, DEFAULT_TENANT_NAME};
use std::future::Future;

/// 新账户。`password` 至少满足所用 service 的最短长度要求。
#[derive(Clone)]
pub struct NewAccount<'a> {
    pub username: &'a str,
    pub display_name: &'a str,
    pub password: &'a str,
}

/// 运维查询看到的账户概况，不含密码哈希、安全戳与密钥。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRecord {
    /// 账户 id，也是认证记录的 subject。
    pub id: i64,
    pub identifier: String,
    pub identifiers: Vec<AccountIdentifier>,
    pub display_name: String,
    pub disabled: bool,
    pub totp_enabled: bool,
}

/// [`AccountAdmin::list_members`] 的一行：账户概况与它在这个租户里的角色。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRecord {
    pub account: AccountRecord,
    pub role: String,
}

/// [`AccountAdmin::rekey_totp`] 的结果：`unreadable` 为 0 时，库里已没有只靠轮换前密钥才解得开的密文。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TotpRekey {
    /// 这次按当前密钥重新加密写回的密钥数。
    pub rekeyed: u64,
    /// 当前与轮换前密钥都解不开的密钥数，这些账户只能由运维 `fly totp reset` 后重新绑定。
    pub unreadable: u64,
}

/// 登录页之外的账户来源（初始化、迁移、后台开户与运维命令）经它写入，实现方把方法写成 `async fn`；
/// 宿主经 [`super::AccountService::admin_ref`] 取得，不必知道具体 service 类型。
pub trait AccountAdmin: Send + Sync + 'static {
    /// 返回是否新建：租户已存在时保留原名，返回 `Ok(false)`，同时提交的两次只有一次得到 `true`，宿主据此只记一条审计日志。
    /// [租户 ID](super::is_valid_tenant_id) 或[名称](super::is_valid_account_name)校验失败时返回 `InvalidName`。
    fn create_tenant(
        &self,
        id: &str,
        name: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    /// 开通租户：建租户并把 `user` 设为角色是 `role` 的第一个成员，两步在一个事务里提交，返回是否建成。租户已存在时什么都不改并返回 `Ok(false)`；
    /// 账户在事务里已不存在时返回 `NotFound`，任何一步失败租户都一并回滚，不留下没有管理员的空租户。名字的校验同 `create_tenant` 与 `add_member`。
    fn provision_tenant(
        &self,
        id: &str,
        name: &str,
        user: i64,
        role: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    fn find_tenant(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<Option<AccountTenant>, AccountError>> + Send;

    /// 按租户 id 升序列出 id 大于 `after` 的租户，至多 `limit` 个；下一页把上一页最后一个 id 传回 `after`。
    fn list_tenants(
        &self,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send;

    /// 按指定排序列与游标列出租户；默认委托 [`Self::list_tenants`] 以保持既有实现零破坏兼容。
    fn list_tenants_sorted(
        &self,
        _sort: TenantListSort,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountTenant>, AccountError>> + Send {
        self.list_tenants(after, limit)
    }

    /// 页码分页：按 `sort` 排序后跳过 `offset` 个、至多取 `limit` 个，连同租户总数。
    fn list_tenants_page(
        &self,
        sort: TenantListSort,
        offset: u64,
        limit: u64,
    ) -> impl Future<Output = Result<(Vec<AccountTenant>, u64), AccountError>> + Send;

    /// 单组织模式幂等确保默认组织（`"default"`）存在，返回是否新建。
    fn ensure_default_tenant(&self) -> impl Future<Output = Result<bool, AccountError>> + Send {
        self.create_tenant(DEFAULT_TENANT, DEFAULT_TENANT_NAME)
    }

    /// 新密码至少要有的字符数，运维命令在提示与报错里写出它。
    fn min_password_chars(&self) -> usize;

    /// 返回新账户的 ID，即 `Viewer::subject`。用户名已被占用时返回 `UsernameTaken`，密码长度不符时返回 `PasswordRejected`。
    /// 用户名或显示名未通过[名称校验](super::is_valid_account_name)时返回 `InvalidName`。
    fn create_user(
        &self,
        account: NewAccount<'_>,
    ) -> impl Future<Output = Result<i64, AccountError>> + Send;

    /// 按规整后的用户名取账户 id。
    fn find_user_id(
        &self,
        username: &str,
    ) -> impl Future<Output = Result<Option<i64>, AccountError>> + Send;

    fn find_by_username(
        &self,
        username: &str,
    ) -> impl Future<Output = Result<Option<AccountRecord>, AccountError>> + Send;

    /// 按账户 id 读，不经用户名规整：存下的用户名未规整的行（规整迁移冲突时的两行）按用户名定位不到。
    fn find_by_id(
        &self,
        user: i64,
    ) -> impl Future<Output = Result<Option<AccountRecord>, AccountError>> + Send;

    /// 账户当前的安全戳，与 `AccountService::login` 交出的 `AccountPrincipal::security_stamp` 同一个值；账户不存在或已停用时为 `None`。
    /// 模拟登录据此给目标账户签发记录，目标随后改密、停用或删除时那条记录在下一次校验时失效。
    fn find_security_stamp(
        &self,
        user: i64,
    ) -> impl Future<Output = Result<Option<String>, AccountError>> + Send;

    /// 按 id 升序列出 id 大于 `after` 的账户，至多 `limit` 个；下一页把上一页最后一个 id 传回 `after`。
    fn list_users(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountRecord>, AccountError>> + Send;

    /// 按指定排序列与游标列出账户；默认委托 [`Self::list_users`] 以保持既有实现零破坏兼容。
    fn list_users_sorted(
        &self,
        _sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountRecord>, AccountError>> + Send {
        let parsed = after.map(parse_id_cursor).transpose();
        async move { self.list_users(parsed?, limit).await }
    }

    /// 只列规整后的用户名以 `prefix`（同样规整）开头的账户，`%` 与 `_` 按字面匹配；按用户名的字节序升序列出用户名大于 `after` 的至多 `limit` 个，下一页把上一页最后一个用户名传回 `after`。
    /// 用户名唯一，顺序与区间都由用户名索引给出，宽前缀每页的成本也只是一页。
    fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountRecord>, AccountError>> + Send;

    /// 按指定排序列与游标列出用户名前缀匹配的账户；默认委托 [`Self::list_users_by_prefix`] 以保持既有实现零破坏兼容。
    fn list_users_by_prefix_sorted(
        &self,
        prefix: &str,
        _sort: UserListSort,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountRecord>, AccountError>> + Send {
        self.list_users_by_prefix(prefix, after, limit)
    }

    /// 页码分页：按 `sort` 排序后跳过 `offset` 个、至多取 `limit` 个，连同符合条件的总数。
    /// `prefix` 为 `Some` 时与 [`Self::list_users_by_prefix`] 同样只列、只数用户名前缀匹配的账户。
    fn list_users_page(
        &self,
        prefix: Option<&str>,
        sort: UserListSort,
        offset: u64,
        limit: u64,
    ) -> impl Future<Output = Result<(Vec<AccountRecord>, u64), AccountError>> + Send;

    /// 按账户 id 升序列出租户 `tenant` 里 id 大于 `after` 的成员，至多 `limit` 个，带各自的角色；租户不存在时是空表。
    /// 每条查询都带租户条件，结果里不会出现别的租户的成员。
    fn list_members_in_tenant(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<MemberRecord>, AccountError>> + Send;

    /// 按指定排序列与游标列出租户 `tenant` 里的成员；默认委托 [`Self::list_members_in_tenant`] 以保持既有实现零破坏兼容。
    fn list_members_in_tenant_sorted(
        &self,
        tenant: &str,
        _sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<MemberRecord>, AccountError>> + Send {
        let parsed = after.map(parse_id_cursor).transpose();
        async move { self.list_members_in_tenant(tenant, parsed?, limit).await }
    }

    /// 页码分页：租户 `tenant` 的成员按 `sort` 排序后跳过 `offset` 个、至多取 `limit` 个，连同该租户的成员总数；列表与计数都带租户条件。
    fn list_members_in_tenant_page(
        &self,
        tenant: &str,
        sort: MemberListSort,
        offset: u64,
        limit: u64,
    ) -> impl Future<Output = Result<(Vec<MemberRecord>, u64), AccountError>> + Send;

    /// 单组织默认入口：列出默认组织（`"default"`）的成员与角色。
    fn list_members(
        &self,
        after: Option<i64>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<MemberRecord>, AccountError>> + Send {
        self.list_members_in_tenant(DEFAULT_TENANT, after, limit)
    }

    /// 单组织默认入口：按指定排序列与游标列出默认组织（`"default"`）的成员与角色。
    fn list_members_sorted(
        &self,
        sort: MemberListSort,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<MemberRecord>, AccountError>> + Send {
        self.list_members_in_tenant_sorted(DEFAULT_TENANT, sort, after, limit)
    }

    /// 停用的账户登录得到与错误密码相同的 `InvalidCredentials`，停用同时换安全戳，已有 session 在下一次校验时失效；启用只恢复登录。账户不存在返回 `NotFound`。
    fn set_disabled(
        &self,
        user: i64,
        disabled: bool,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 不校验当前密码的重置：新哈希与新安全戳同一次写入，已有 session 在下一次校验时失效。
    /// 账户不存在返回 `NotFound`，新密码不合长度要求返回 `PasswordRejected`。
    fn set_password(
        &self,
        user: i64,
        password: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 删除账户连同它的成员关系与两步验证，用户名随即可以重新开户；账户不存在返回 `NotFound`，业务表经外键引用它时返回 `Referenced` 且什么都不删。
    /// 账户的 session 在下一次校验时失效；`fly user delete` 提交后另外撤销这个 subject 的全部认证记录。
    fn delete_user(&self, user: i64) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 返回是否新加了成员关系：已是成员时保留原角色，返回 `Ok(false)`，同时提交的两次加入只有一次得到 `true`。
    /// [租户 ID](super::is_valid_tenant_id) 或[角色名](super::is_valid_account_name)校验失败时返回 `InvalidName`。
    fn add_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    /// 单组织默认入口：向默认组织（`"default"`）加入成员。
    fn add_member(
        &self,
        user: i64,
        role: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send {
        self.add_member_in_tenant(user, DEFAULT_TENANT, role)
    }

    /// 改成员角色（权限判定由调用方经 `kxed_core::auth::Authorizer` 统一承担）。
    /// 用户不属于该租户时返回 `NotMember`，新角色未通过[名称校验](super::is_valid_account_name)时返回 `InvalidName`。
    fn update_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 单组织默认入口：修改默认组织（`"default"`）中成员的角色。
    fn update_member(
        &self,
        user: i64,
        role: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send {
        self.update_member_in_tenant(user, DEFAULT_TENANT, role)
    }

    /// 移出租户，账户与它在其他租户的成员关系保留；不是成员返回 `NotMember`。
    fn remove_member_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 单组织默认入口：从默认组织（`"default"`）移出成员。
    fn remove_member(&self, user: i64) -> impl Future<Output = Result<(), AccountError>> + Send {
        self.remove_member_in_tenant(user, DEFAULT_TENANT)
    }

    fn find_role_in_tenant(
        &self,
        user: i64,
        tenant: &str,
    ) -> impl Future<Output = Result<Option<String>, AccountError>> + Send;

    /// 单组织默认入口：查询用户在默认组织（`"default"`）中的角色。
    fn find_role(
        &self,
        user: i64,
    ) -> impl Future<Output = Result<Option<String>, AccountError>> + Send {
        self.find_role_in_tenant(user, DEFAULT_TENANT)
    }

    /// 迁入既有 TOTP 密钥（原始字节），清掉待启用状态与恢复码并换安全戳。账户不存在返回 `NotFound`。
    fn import_totp(
        &self,
        user: i64,
        secret: &[u8],
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 用户丢了验证器与恢复码时由管理员清除两步验证：密钥、待启用状态与恢复码一并清掉并换安全戳，之后只凭密码登录。
    /// 账户不存在返回 `NotFound`。
    fn reset_totp(&self, user: i64) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 轮换 TOTP 加密密钥后，把只有轮换前密钥解得开的已存密钥按当前密钥重新加密；幂等，可重复执行。
    fn rekey_totp(&self) -> impl Future<Output = Result<TotpRekey, AccountError>> + Send;
}
