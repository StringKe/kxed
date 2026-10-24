use super::{AccountError, AccountTenant, ManagerGuard};
use std::future::Future;

/// 用户名、显示名、租户 id、租户名与成员角色的字符数上限。
pub const MAX_ACCOUNT_NAME_CHARS: usize = 80;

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
    pub username: String,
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

/// [`AccountAdmin::rekey_totp`] 的结果：`unreadable` 为 0 时，库里已没有只靠旧密钥才解得开的密文。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TotpRekey {
    /// 这次按当前密钥重新加密写回的密钥数。
    pub rekeyed: u64,
    /// 当前与旧密钥都解不开的密钥数，这些账户只能由运维 `fly totp reset` 后重新绑定。
    pub unreadable: u64,
}

/// 登录页之外的账户来源（初始化、迁移、后台开户与运维命令）经它写入，实现方把方法写成 `async fn`；
/// 宿主经 [`super::AccountService::admin_ref`] 取得，不必知道具体 service 类型。
pub trait AccountAdmin: Send + Sync + 'static {
    /// 返回是否新建：租户已存在时保留原名，返回 `Ok(false)`，同时提交的两次只有一次得到 `true`，宿主据此只记一条审计日志。
    /// id 不合 [`is_valid_tenant_id`] 或名字不合 [`is_valid_account_name`] 返回 `InvalidName`。
    fn create_tenant(
        &self,
        id: &str,
        name: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    /// 开通租户：建租户并把 `user` 设为角色是 `role` 的第一个成员，两步在一个事务里提交，返回是否建成。租户已存在时什么都不改，
    /// 返回 `Ok(false)`；账户在事务里已不存在时返回 `NotFound`，任何一步失败租户都一并回滚，不留下没有管理员的空租户。名字的校验同 `create_tenant` 与 `add_member`。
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

    /// 新密码至少要有的字符数，运维命令在提示与报错里写出它。
    fn min_password_chars(&self) -> usize;

    /// 返回新账户的 id，它就是 `Viewer::subject`。用户名已被占用返回 `UsernameTaken`，密码不合长度返回 `PasswordRejected`，
    /// 用户名或显示名不合 [`is_valid_account_name`] 返回 `InvalidName`。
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

    /// 按账户 id 读，不经用户名规整：存下的用户名已不是规整形式的旧行（规整迁移冲突时的两行）按用户名定位不到。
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

    /// 只列规整后的用户名以 `prefix`（同样规整）开头的账户，`%` 与 `_` 按字面匹配；按用户名的字节序升序列出用户名大于 `after` 的至多 `limit` 个，
    /// 下一页把上一页最后一个用户名传回 `after`。用户名唯一，顺序与区间都由用户名索引给出，宽前缀每页的成本也只是一页。
    fn list_users_by_prefix(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<AccountRecord>, AccountError>> + Send;

    /// 按账户 id 升序列出租户 `tenant` 里 id 大于 `after` 的成员，至多 `limit` 个，带各自的角色；租户不存在时是空表。
    /// 每条查询都带租户条件，结果里不会出现别的租户的成员。
    fn list_members(
        &self,
        tenant: &str,
        after: Option<i64>,
        limit: u64,
    ) -> impl Future<Output = Result<Vec<MemberRecord>, AccountError>> + Send;

    /// 停用的账户登录得到与错误密码相同的 `InvalidCredentials`，停用同时换安全戳，已有 session 在下一次校验时失效；启用只恢复登录。账户不存在返回 `NotFound`。
    fn set_disabled(
        &self,
        user: i64,
        disabled: bool,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 不校验当前密码的重置：新哈希与新安全戳同一次写入，旧 session 在下一次校验时失效。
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
    /// 租户 id 不合 [`is_valid_tenant_id`] 或角色不合 [`is_valid_account_name`] 返回 `InvalidName`。
    fn add_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
    ) -> impl Future<Output = Result<bool, AccountError>> + Send;

    /// 改成员角色：在一个事务里锁住这个租户里角色属于 `manager_guard.managers()` 的成员行、目标行与 `manager_guard.actor()` 的行，按 [`ManagerGuard::check`] 判定，
    /// 不放行时什么都不改并返回它的 `LastManager` 或 `Denied`；两个管理员同时互相降级时只有一次生效。新角色在该账户的下一次校验时生效。
    /// 不是成员返回 `NotMember`，新角色不合 [`is_valid_account_name`] 返回 `InvalidName`。
    fn update_member(
        &self,
        user: i64,
        tenant: &str,
        role: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 移出租户，账户与它在其他租户的成员关系保留；它在这个租户下的 session 在下一次校验时失效。
    /// 守卫、锁与被拒的结局同 [`Self::update_member`]，不是成员返回 `NotMember`。
    fn remove_member(
        &self,
        user: i64,
        tenant: &str,
        manager_guard: ManagerGuard<'_>,
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    fn find_role(
        &self,
        user: i64,
        tenant: &str,
    ) -> impl Future<Output = Result<Option<String>, AccountError>> + Send;

    /// 迁入既有 TOTP 密钥（原始字节），清掉待启用状态与恢复码并换安全戳。账户不存在返回 `NotFound`。
    fn import_totp(
        &self,
        user: i64,
        secret: &[u8],
    ) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 用户丢了验证器与恢复码时由管理员清除两步验证：密钥、待启用状态与恢复码一并清掉并换安全戳，之后只凭密码登录。
    /// 账户不存在返回 `NotFound`。
    fn reset_totp(&self, user: i64) -> impl Future<Output = Result<(), AccountError>> + Send;

    /// 轮换 TOTP 加密密钥后，把只有旧密钥解得开的已存密钥按当前密钥重新加密；幂等，可重复执行。
    fn rekey_totp(&self) -> impl Future<Output = Result<TotpRekey, AccountError>> + Send;
}

/// 用户名、显示名、租户 id、租户名与成员角色的共同规则：非空、首尾没有空白、不超过 [`MAX_ACCOUNT_NAME_CHARS`] 个字符，
/// 不含控制字符、双向控制符与 `Default_Ignorable_Code_Point`。这些值会出现在别人的页面与运维终端上：换行与方向控制符能伪造出另一行内容，
/// 零宽字符让 `admin\u{200B}` 看起来与 `admin` 相同。
pub fn is_valid_account_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= MAX_ACCOUNT_NAME_CHARS
        && !name.chars().any(|ch| ch.is_control() || invisible(ch))
}

/// 只解析 subject、不核对 guard：按 viewer 取账户 id 时 service 写 [`super::GuardBinding::account_id_of`]，handler 写 `FlyAccounts::actor_of`。
/// 只认规范十进制写法，`007`、`+7` 与 `-0` 不是账户，与 `#[tenant]` 的租户值同一口径；上面两条路径与账户页面都按这一条解析。
pub fn account_id(subject: &str) -> Option<i64> {
    let id: i64 = subject.parse().ok()?;
    (id.to_string() == subject).then_some(id)
}

/// 租户 id 另要能作一个路径段：它替换账户 home 里的 `{tenant}`，含 `/` 或等于点段的 id 入库后没有可达的地址。
pub fn is_valid_tenant_id(id: &str) -> bool {
    is_valid_account_name(id) && !id.contains('/') && !matches!(id, "." | "..")
}

/// 双向控制符加 Unicode `Default_Ignorable_Code_Point`，与 auth `with_accounts()` 的 `invisible` 同一份集合；
/// 两侧的用例都逐码位核对同目录的 `invisible.txt`，改集合时先改这份清单。
fn invisible(ch: char) -> bool {
    matches!(ch,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFF8}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_reject_control_direction_and_invisible_characters() {
        for name in ["alice", "Alice Admin", "张伟", "a".repeat(80).as_str()] {
            assert!(is_valid_account_name(name), "{name:?}");
        }
        let too_long = "a".repeat(81);
        for name in [
            "",
            " alice",
            "alice ",
            "x\n1  root",
            "tab\tbed",
            "bell\u{7}",
            "rtl\u{202E}txt",
            "mark\u{200F}",
            "isolate\u{2067}",
            "admin\u{200B}",
            "ad\u{00AD}min",
            "join\u{2060}er",
            "\u{FEFF}bom",
            too_long.as_str(),
        ] {
            assert!(!is_valid_account_name(name), "{name:?}");
        }
    }

    #[test]
    fn invisible_characters_match_the_shared_list() {
        let listed: Vec<std::ops::RangeInclusive<u32>> = include_str!("invisible.txt")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (start, end) = line.split_once("..").unwrap_or((line, line));
                let hex = |value: &str| u32::from_str_radix(value, 16).unwrap();
                hex(start)..=hex(end)
            })
            .collect();
        for code in 0..=0x10FFFF_u32 {
            if let Some(ch) = char::from_u32(code) {
                let expected = listed.iter().any(|range| range.contains(&code));
                assert_eq!(invisible(ch), expected, "U+{code:04X}");
            }
        }
    }

    #[test]
    fn account_ids_accept_only_the_canonical_decimal_form() {
        assert_eq!(account_id("7"), Some(7));
        assert_eq!(account_id("-3"), Some(-3));
        assert_eq!(account_id("0"), Some(0));
        for subject in [
            "007",
            "+7",
            "-0",
            " 7",
            "7 ",
            "",
            "seven",
            "9223372036854775808",
        ] {
            assert_eq!(account_id(subject), None, "{subject:?}");
        }
    }

    #[test]
    fn tenant_ids_must_also_fit_one_path_segment() {
        for id in ["acme", "Acme Inc", "租户-1", "a.b", "a?b#c", "100%"] {
            assert!(is_valid_tenant_id(id), "{id:?}");
        }
        for id in ["a/b", "/", ".", "..", "", " acme", "x\n1"] {
            assert!(!is_valid_tenant_id(id), "{id:?}");
        }
    }
}
