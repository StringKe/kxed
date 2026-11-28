/// 代登录者写入的调用者：`FlyAccounts::actor_of(&viewer)` 从可信 viewer 取得，交给 `FlyAccounts::admin_for` 与 [`super::ManagerGuard::with_actor`]。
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
    /// 不做任何校验，把 `id` 当作调用者，只给 id 来自服务端数据的运维命令、Seeder 与测试；`admin_for` 与守卫按它重读角色，传入管理员的 id 就是以他的身份写入。
    /// 请求体、表单、路径与动作参数里的 id 不能交给它，handler 写 `actor_of(&viewer)`。
    pub fn trusted_unchecked(id: i64) -> Self {
        Self(id)
    }

    /// 调用者的账户 id：审计日志的 `actor` 字段，实现方在事务里按它锁住成员行。
    pub fn id(self) -> i64 {
        self.0
    }
}
