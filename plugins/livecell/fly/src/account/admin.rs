use super::AccountError;
use std::future::Future;
use std::pin::Pin;

/// 新账户。`password` 至少满足所用 service 的最短长度要求。
#[derive(Clone)]
pub struct NewAccount<'a> {
    pub username: &'a str,
    pub display_name: &'a str,
    pub password: &'a str,
}

pub type AdminFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AccountError>> + Send + 'a>>;

/// 登录页之外的账户来源（初始化、迁移、后台开户与运维命令）经它写入；
/// 宿主经 [`super::AccountService::admin`] 取得，不必知道具体 service 类型。
pub trait AccountAdmin: Send + Sync + 'static {
    /// 租户已存在时保留原名，返回 `Ok`。
    fn create_tenant<'a>(&'a self, id: &'a str, name: &'a str) -> AdminFuture<'a, ()>;
    /// 返回新账户的 id，它就是 `Viewer::subject`；用户名已被占用时返回 `Conflict`。
    fn create_user<'a>(&'a self, account: NewAccount<'a>) -> AdminFuture<'a, i64>;
    fn find_user<'a>(&'a self, username: &'a str) -> AdminFuture<'a, Option<i64>>;
    /// 不校验当前密码的重置：新哈希与新安全戳同一次写入，旧 session 在下一次校验时失效。
    /// 账户不存在返回 `Denied`，新密码不合长度要求返回 `Conflict`。
    fn set_password<'a>(&'a self, user: i64, password: &'a str) -> AdminFuture<'a, ()>;
    /// 成员关系已存在时保留原角色，返回 `Ok`。
    fn add_member<'a>(&'a self, user: i64, tenant: &'a str, role: &'a str) -> AdminFuture<'a, ()>;
    fn remove_member<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, ()>;
    fn role<'a>(&'a self, user: i64, tenant: &'a str) -> AdminFuture<'a, Option<String>>;
    /// 迁入既有 TOTP 密钥（原始字节），清掉待启用状态与恢复码并换安全戳。
    fn import_totp<'a>(&'a self, user: i64, secret: &'a [u8]) -> AdminFuture<'a, ()>;
}

/// 验证器 App 与旧系统导出的 TOTP 密钥是 RFC 4648 base32 文本；忽略大小写、空白与 `=` 填充。
pub fn decode_totp_secret(text: &str) -> Option<Vec<u8>> {
    let normalized: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '=')
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    let secret = data_encoding::BASE32_NOPAD
        .decode(normalized.as_bytes())
        .ok()?;
    (!secret.is_empty()).then_some(secret)
}
