mod create;
mod edit;
mod form;
mod list;
mod record_trail;
#[cfg(test)]
mod tests;
mod view;
mod view_children;
mod view_extras;
mod view_refresh;

pub use create::CreatePage;
pub use edit::EditPage;
pub(crate) use edit::{edit_from_view, view_return};
pub use list::{ListPage, RecordTarget};
pub use record_trail::RecordTrail;
pub use view::ViewPage;

use crate::fly::i18n;
use crate::fly::resource::{
    ResourceError, ResourceErrorKind, ResourceOperation, ResourcePage, access::authorize,
};
use crate::sdui::{
    LiveError, LiveResult, MountCtx, MountReason, PageLanguage, ProcedureRunner, Procedures, Text,
};

/// 新建保存成功后去哪一页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterCreate {
    /// 回列表页。
    Index,
    /// 进新建记录的编辑页。
    Edit,
    /// 进新建记录的详情页；viewer 对这条记录没有查看权限时回列表页。
    View,
}

/// 编辑保存成功后去哪一页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterUpdate {
    /// 留在编辑页，表单回填保存后的记录。
    Stay,
    /// 进这条记录的详情页；viewer 对这条记录没有查看权限时留在编辑页。
    View,
}

/// 保存后重新裁决查看权限：写入可能改变记录归属，旧裁决不再可信。暂时判不出来时按没有权限处理，去原来的页面。
async fn can_view<R: crate::fly::ResourceContract>(
    resource: &R,
    viewer: &crate::Viewer,
    id: &R::Id,
) -> bool {
    authorize(resource, viewer, Some(id), ResourceOperation::View)
        .await
        .is_ok()
}

/// 页面 ctx 的 procedure runner；没装 `LivecellPlugin` 时为 None，绑定 procedure 的动作因此判为失败而不是放行。
pub(crate) fn runner_of(procedures: LiveResult<Procedures<'_>>) -> Option<&dyn ProcedureRunner> {
    procedures.ok().map(|procedures| procedures.runner())
}

/// 应用写给页头的标题与副标题，与 `submit_label` 同一种值：`Text::msg(key)` 在每次 mount 时按页面语言写进 `ResourcePage`。
#[derive(Clone, Default)]
struct PageCopy {
    heading: Option<Text>,
    subheading: Option<Text>,
}

impl PageCopy {
    fn apply(&self, page: ResourcePage, language: &impl PageLanguage) -> ResourcePage {
        let page = match &self.heading {
            Some(heading) => page.heading(i18n::label(language, heading)),
            None => page,
        };
        match &self.subheading {
            Some(subheading) => page.subheading(i18n::label(language, subheading)),
            None => page,
        }
    }
}

/// 重挂与站内导航遇暂时故障时让 mount 失败：host 回可重试的 503，浏览器保留原页与未保存输入再试。
/// 首次进入没有可保留的输入，渲染错误页比裸 503 更有用，因此照常返回 Ok。
fn mount_outcome(ctx: &mut MountCtx<'_>, error: Option<&ResourceError>) -> LiveResult {
    let retained = matches!(ctx.reason(), MountReason::Remount | MountReason::Navigate);
    match error {
        Some(error) if retained && error.is_retryable() => Err(LiveError::from(error.clone())),
        _ => Ok(()),
    }
}

/// 打开记录页（直接输入地址或点链接）被拒时留痕；重启后的重挂复用的是先前已放行的访问，不再记。
fn denied_mount(
    ctx: &MountCtx<'_>,
    routes: &crate::fly::resource::ResourceRoutes,
) -> Option<Option<String>> {
    (ctx.reason() != MountReason::Remount).then(|| routes.id_of(ctx).map(str::to_string))
}

async fn report_denied_mount<R: crate::fly::ResourceContract>(
    attempt: Option<Option<String>>,
    error: Option<&ResourceError>,
    operation: &str,
) {
    if let (Some(id), Some(error)) = (attempt, error) {
        crate::fly::resource::denied::report::<R>(error, operation, id).await;
    }
}

/// 带 Fly 目录条目，结果页按 page locale 显示。
fn missing_id() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::NotFound, "fly-record-id-missing")
}

/// 失败页的重试入口重新进入同一地址，关联页面的父记录路径因此不会丢。
fn location(ctx: &MountCtx<'_>) -> String {
    match ctx.query() {
        Some(query) if !query.is_empty() => format!("{}?{query}", ctx.path()),
        _ => ctx.path().to_string(),
    }
}
