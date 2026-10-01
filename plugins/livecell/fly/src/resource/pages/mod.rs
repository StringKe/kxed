mod create;
mod edit;
mod list;
mod view;

pub use create::{AfterCreate, CreatePage};
pub use edit::EditPage;
pub use list::{ListPage, RecordTarget};
pub use view::ViewPage;

use crate::resource::ResourceError;
use kxed_livecell_sdui::{MountContext, MountReason};

/// 重挂与站内导航遇暂时故障时让 mount 失败：host 回可重试的 503，浏览器保留原页与未保存输入再试。
/// 首次进入没有可保留的输入，渲染错误页比裸 503 更有用，因此照常返回 Ok。
fn mount_outcome(
    context: &mut MountContext<'_>,
    error: Option<&ResourceError>,
) -> Result<(), String> {
    let retained = matches!(
        context.reason(),
        MountReason::Remount | MountReason::Navigate
    );
    match error {
        Some(error) if retained && error.is_retryable() => {
            context.mark_unavailable();
            Err(error.message().to_string())
        }
        _ => Ok(()),
    }
}

/// 失败页的重试入口重新进入同一地址，关联页面的父记录路径因此不会丢。
fn location(context: &MountContext<'_>) -> String {
    match context.query() {
        Some(query) if !query.is_empty() => format!("{}?{query}", context.path()),
        _ => context.path().to_string(),
    }
}
