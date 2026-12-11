//! Resource CRUD 四页通用渲染 Hook 与单页覆写类型。

use super::ResourceContract;
use crate::sdui::{Html, RenderCtx};

/// Resource CRUD 四页的标准渲染插槽位置。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceRenderHook {
    /// 列表页表格上方（页头下方）。
    ListBefore,
    /// 列表页表格下方。
    ListAfter,
    /// 新建页表单上方。
    CreateFormBefore,
    /// 新建页表单下方。
    CreateFormAfter,
    /// 编辑页表单上方。
    EditFormBefore,
    /// 编辑页表单下方。
    EditFormAfter,
    /// 详情页正文上方。
    ViewBefore,
    /// 详情页正文下方。
    ViewAfter,
}

/// Resource 在 Panel 中注册的四类标准页面，供单页覆写（对标 Filament `getPages()`）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourcePageKind {
    List,
    Create,
    View,
    Edit,
}

/// 在资源页正文前后按需拼接 [`ResourceContract::render_hook`] 产出的只读片段。
pub(crate) fn wrap_resource_hooks<R: ResourceContract>(
    resource: &R,
    ctx: &RenderCtx<'_>,
    before: ResourceRenderHook,
    after: ResourceRenderHook,
    body: Html,
) -> Html {
    let Some(viewer) = ctx.viewer() else {
        return body;
    };
    let head = resource.render_hook(before, viewer);
    let tail = resource.render_hook(after, viewer);
    if head.is_none() && tail.is_none() {
        return body;
    }
    let mut parts = Vec::with_capacity(3);
    if let Some(h) = head {
        parts.push(h);
    }
    parts.push(body);
    if let Some(t) = tail {
        parts.push(t);
    }
    Html::fragment(parts)
}

pub(crate) fn wrap_create_hooks<R: ResourceContract>(
    r: &R,
    ctx: &RenderCtx<'_>,
    body: Html,
) -> Html {
    wrap_resource_hooks(
        r,
        ctx,
        ResourceRenderHook::CreateFormBefore,
        ResourceRenderHook::CreateFormAfter,
        body,
    )
}

pub(crate) fn wrap_view_hooks<R: ResourceContract>(r: &R, ctx: &RenderCtx<'_>, body: Html) -> Html {
    wrap_resource_hooks(
        r,
        ctx,
        ResourceRenderHook::ViewBefore,
        ResourceRenderHook::ViewAfter,
        body,
    )
}
