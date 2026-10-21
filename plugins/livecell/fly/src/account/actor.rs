/// 代登录者写入的调用者：`FlyAccounts::actor_of(&viewer)` 从可信 viewer 取得，交给 `FlyAccounts::admin_for` 与 [`super::ManagerGuard::with_actor`]。
/// 没有 `From<i64>`：请求体、表单与动作参数里的 id 不能直接当作调用者。
///
/// ```
/// use kxed_livecell_fly::account::FlyActor;
///
/// assert_eq!(FlyActor::trusted(7).id(), 7);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlyActor(i64);

impl FlyActor {
    /// `id` 必须是已按账户所属 guard 核对过的账户 id：`actor_of`、按 viewer 判定的内置页面、运维命令、Seeder 与测试使用。
    pub fn trusted(id: i64) -> Self {
        Self(id)
    }

    /// 调用者的账户 id：审计日志的 `actor` 字段，实现方在事务里按它锁住成员行。
    pub fn id(self) -> i64 {
        self.0
    }
}
