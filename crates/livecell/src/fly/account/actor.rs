/// 从可信 viewer 取得的操作者身份，供 `FlyAccounts::admin_for` 记录审计。
/// 没有 `From<i64>`：请求体、表单与动作参数里的 id 不能直接当作调用者。
///
/// ```
/// use kxed_livecell::fly::account::FlyActor;
///
/// assert_eq!(FlyActor::trusted_unchecked(7).id(), 7);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyActor(i64);

impl FlyActor {
    /// 直接信任服务端提供的账户 ID，供运维命令、Seeder 和测试绑定审计操作者。调用方负责授权。
    /// 请求处理函数使用 `FlyAccounts::actor_of(&viewer)`，不能直接信任客户端传入的 ID。
    pub fn trusted_unchecked(id: i64) -> Self {
        Self(id)
    }

    /// 审计日志 `actor` 字段使用的账户 ID。
    pub fn id(self) -> i64 {
        self.0
    }
}
