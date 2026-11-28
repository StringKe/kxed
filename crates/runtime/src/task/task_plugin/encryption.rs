use kxed_core::crypto::AppConfig;
use kxed_core::plugin::PluginResult;
use std::sync::Arc;

/// `config check` 预检与 start 共用：缺 `app.key` 时第一次提交才失败会被当成运行期故障，启动前就拒绝。
/// 没有加密声明时不读 `app` 配置。
pub(super) fn check_encryption(app: impl FnOnce() -> PluginResult<Arc<AppConfig>>) -> PluginResult {
    let tasks = crate::task::validate_registry().map_err(|error| error.to_string())?;
    if tasks.iter().all(|task| !task.encrypted) {
        return Ok(());
    }
    tasks.check_encryption(app()?.has_key()).map_err(Into::into)
}
