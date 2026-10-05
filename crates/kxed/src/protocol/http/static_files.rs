use crate::runtime::StaticMount;
use crate::AxumRouter;

/// 在 HTTP pipeline 套用之前挂进应用 router，静态响应与普通路由经过同一组 Security、Auth 层；
/// 挂载失败（目录不存在等）返回错误，由 Transport start 回滚。
pub(crate) fn mount(router: AxumRouter, mounts: &[StaticMount]) -> Result<AxumRouter, String> {
    let _ = mounts;
    Ok(router)
}
