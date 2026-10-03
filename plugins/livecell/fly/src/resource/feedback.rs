//! 页面反馈：终局失败按种类换成 SDUI 的结果页，删除统一用贴着触发按钮的 Popconfirm。
//! 无权、不存在与读取失败各有自己的状态码和出路，不会互相冒充，也不会伪装成空列表。

use super::{ResourceError, ResourceErrorKind, ACTION_DELETE};
use kxed_livecell_sdui::{
    Color, EventContext, Link, OverlayPlacement, Popconfirm, ResultView, Schema, StatusView,
    ViewState,
};

/// 终局失败的页面主体。`back` 回到允许访问的上一级，`retry` 重新进入当前地址。
pub(crate) fn failure_view(error: &ResourceError, back: Option<Link>, retry: String) -> StatusView {
    let message = error.message().to_string();
    let mut extra = Schema::new();
    match error.kind() {
        ResourceErrorKind::Denied => {
            extra = extra.components(back);
            StatusView::make(ViewState::Forbidden)
                .forbidden(ResultView::forbidden().subtitle(message).extra(extra))
        }
        ResourceErrorKind::NotFound => {
            extra = extra.components(back);
            let result = ResultView::not_found()
                .title("Record not found")
                .subtitle(message)
                .extra(extra);
            StatusView::make(ViewState::NotFound).not_found(result)
        }
        // 原样重进只会得到同样的结果，因此只给返回。
        ResourceErrorKind::Invalid => {
            extra = extra.components(back);
            let result = ResultView::error()
                .title("Invalid request")
                .subtitle(message.clone())
                .extra(extra);
            StatusView::make(ViewState::Error(message)).error(result)
        }
        _ => {
            extra = extra
                .component(Link::make("Try again", retry).color(Color::Primary))
                .components(back);
            let result = ResultView::error()
                .title("Unable to load")
                .subtitle(message.clone())
                .extra(extra);
            StatusView::make(ViewState::Error(message)).error(result)
        }
    }
}

/// 写操作失败的反馈：一律发通知；输入非法且标了字段时，文案再落到 `field_path` 换算出的字段下方。
pub(crate) fn report_write_error(
    context: &mut EventContext<'_>,
    error: &ResourceError,
    field_path: impl Fn(&str) -> String,
) {
    context.notify(error.level(), error.message());
    if let (ResourceErrorKind::Invalid, Some(field)) = (error.kind(), error.field()) {
        context.invalidate(field_path(field), error.message());
    }
}

pub(crate) fn back_link(plural: String, url: String) -> Link {
    Link::make(format!("Back to {plural}"), url)
}

/// 单条记录的删除。确认按钮才带 wire 调用，焦点先落在取消上，回车不会直接删除。
pub(crate) fn delete_confirm(label: &str) -> Popconfirm {
    Popconfirm::make(ACTION_DELETE)
        .label("Delete")
        .color(Color::Danger)
        .outlined()
        .title(format!("Delete this {label}?"))
        .description("This cannot be undone.")
        .confirm_label("Delete")
}

/// 页头的删除贴在页面顶部，向下展开才不会被视口上沿截掉。
pub(crate) fn header_delete(label: &str) -> Popconfirm {
    delete_confirm(label).placement(OverlayPlacement::Bottom)
}
