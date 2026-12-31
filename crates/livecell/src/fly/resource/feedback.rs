//! 页面反馈：终局失败按种类换成 SDUI 的结果页，删除统一用 Modal 确认（选用规则见 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」）。
//! 无权的首屏状态码是 403，不存在是 404；读取失败不改状态码，显示错误页并给出重试。三者都不显示成空列表。

use super::{ACTION_DELETE, ResourceError, ResourceErrorKind};
use crate::fly::i18n::{msg, msg_with};
use crate::sdui::actions::modal_open_field;
use crate::sdui::value::boolean_state;
use crate::sdui::{
    Action, Closure, Color, EventCtx, Link, ResultView, Schema, StatusView, ViewState, modal_scope,
};

/// 终局失败的页面主体。`back` 回到允许访问的上一级，`retry` 重新进入当前地址。
/// `page_heading`：结果页外层没有页头时为真，结论标题写成整页唯一的 h1。
pub(crate) fn failure_view(
    error: &ResourceError,
    back: Option<Link>,
    retry: String,
    page_heading: bool,
) -> StatusView {
    let heading = |result: ResultView| {
        if page_heading {
            result.page_heading()
        } else {
            result
        }
    };
    // 读取失败的原文来自后端，可能带库名与地址，只进日志，页面显示固定文案。
    let shown = if error.kind() == ResourceErrorKind::Failed && error.builtin_message().is_none() {
        tracing::warn!(target: "kxed::livecell", error = %error.message(), "resource page load failed");
        ResourceError::operation(ResourceErrorKind::Failed)
    } else {
        error.clone()
    };
    let message = shown.message().to_string();
    let subtitle = Closure::new(move |ctx| shown.localized_message(ctx));
    let title = msg(error.status_heading());
    let back = back.map(Link::button);
    // 返回是唯一出路时都是主按钮，403、404 与记录无效的结果页按钮同一个样式。
    let sole_exit = |back: Option<Link>| back.map(|link| link.color(Color::Primary));
    let mut extra = Schema::new();
    match error.kind() {
        ResourceErrorKind::Denied => {
            extra = extra.components(sole_exit(back));
            let result = ResultView::forbidden()
                .title(title)
                .subtitle(subtitle)
                .request_id()
                .extra(extra);
            let result = heading(result);
            StatusView::make(ViewState::Forbidden).forbidden(result)
        }
        ResourceErrorKind::NotFound => {
            extra = extra.components(sole_exit(back));
            let result = ResultView::not_found()
                .title(title)
                .subtitle(subtitle)
                .request_id()
                .extra(extra);
            let result = heading(result);
            StatusView::make(ViewState::NotFound).not_found(result)
        }
        // 原样重进只会得到同样的结果，因此只给返回。
        ResourceErrorKind::Invalid => {
            extra = extra.components(sole_exit(back));
            let result = ResultView::error()
                .title(title)
                .subtitle(subtitle)
                .request_id()
                .extra(extra);
            let result = heading(result);
            StatusView::make(ViewState::Error(message)).error(result)
        }
        _ => {
            extra = extra
                .component(
                    Link::make(msg("fly-try-again"), retry)
                        .color(Color::Primary)
                        .button(),
                )
                .components(back);
            let result = ResultView::error()
                .title(title)
                .subtitle(subtitle)
                .request_id()
                .extra(extra);
            let result = heading(result);
            StatusView::make(ViewState::Error(message)).error(result)
        }
    }
}

/// 失败通知，文案按事件的 page locale 与应用目录解析。
pub(crate) fn notify_error(ctx: &mut EventCtx<'_>, error: &ResourceError) {
    let message = error.localized_message(&ctx);
    ctx.notify(error.level(), message);
}

/// 菜单里那份删除弹窗的 key 后缀：同一行的删除在行内与「更多」里各有一份，key 不能相同。
pub(crate) const MENU_DELETE_SUFFIX: &str = ":menu";

/// 删除被业务拒绝时把原因写进仍开着的确认弹窗，浏览器收到校验错误就不收起它。返回 false 时由页面按自己的方式反馈：
/// 系统故障不归用户处理，记录已不存在时弹窗会随那一行一起消失，没有打开的弹窗也就没有落点。
pub(crate) fn delete_refused(ctx: &mut EventCtx<'_>, key: &str, error: &ResourceError) -> bool {
    if matches!(
        error.kind(),
        ResourceErrorKind::Failed | ResourceErrorKind::NotFound
    ) {
        return false;
    }
    let is_open =
        |key: &String| boolean_state(ctx.field_store().get(modal_open_field(key))) == Some(true);
    let Some(key) = [key.to_owned(), format!("{key}{MENU_DELETE_SUFFIX}")]
        .into_iter()
        .find(is_open)
    else {
        return false;
    };
    let message = error.localized_message(&ctx);
    ctx.add_error(modal_scope(&key), message);
    true
}

/// 表单写入失败的反馈：标了字段的错误不分种类落在字段下方，返回 `None`；
/// 其余错误返回文案，由页面常驻在提交区上方，不发会自动消失的通知。
/// `with_field_errors` 的错误两处都落。
pub(crate) fn form_write_error(ctx: &mut EventCtx<'_>, error: &ResourceError) -> Option<String> {
    form_write_error_scoped(ctx, None, error)
}

/// 支持作用域表单的写入错误回显：带 `scope` 时把字段错落到 `{scope}.{field}`。
pub(crate) fn form_write_error_scoped(
    ctx: &mut EventCtx<'_>,
    scope: Option<&str>,
    error: &ResourceError,
) -> Option<String> {
    let message = error.localized_message(&ctx);
    match error.field() {
        Some(field) => {
            add_field_errors(
                ctx,
                error,
                |name| match scope {
                    Some(prefix) => format!("{prefix}.{name}"),
                    None => name.to_string(),
                },
                field,
                message.clone(),
            );
            error.has_page_notice().then_some(message)
        }
        None => Some(message),
    }
}

/// 多字段校验结果逐条落到各自字段，单字段错误落到 `field`；`path` 把字段名换成页面上的字段路径。
pub(crate) fn add_field_errors(
    ctx: &mut EventCtx<'_>,
    error: &ResourceError,
    path: impl Fn(&str) -> String,
    field: &str,
    message: String,
) {
    if error.field_errors().is_empty() {
        ctx.add_error(path(field), message);
        return;
    }
    for (name, messages) in error.field_errors() {
        for message in messages {
            ctx.add_error(path(name), message.clone());
        }
    }
}

/// 资源名放进句中时的写法：首字母大写、其余小写的单词改小写，缩写与混合大小写（API、iPhone）保持原样。
pub(crate) fn inline_name(name: &str) -> String {
    name.split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) if first.is_uppercase() && chars.clone().all(|c| !c.is_uppercase()) => {
                    first.to_lowercase().chain(chars).collect()
                }
                _ => word.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn back_link(plural: String, url: String) -> Link {
    Link::make(
        msg_with("fly-back-to", vec![("resource", plural.into())]),
        url,
    )
    .skeleton(crate::sdui::RouteSkeleton::List)
}

/// 单条记录的删除。删除是破坏性操作，按风险等级用 Modal 确认；确认按钮才带 wire 调用。
/// 触发按钮的 variant 由所在位置决定：页头描边，行内 subtle。
/// `recoverable` 是 viewer 能在回收站恢复它：说明写成可以恢复，不承诺做不到的事，也不吓唬能撤回的删除。
pub(crate) fn delete_confirm(label: String, recoverable: bool) -> Action {
    delete_confirm_as(ACTION_DELETE, label, recoverable)
}

/// 指定自定义删除动作名（用于嵌入式子表命名空间隔离）的删除确认。
pub(crate) fn delete_confirm_as(
    action: impl crate::sdui::IntoClosure<String>,
    label: String,
    recoverable: bool,
) -> Action {
    let consequence = match recoverable {
        true => "fly-delete-recoverable",
        false => "fly-delete-irreversible",
    };
    Action::make(action)
        .label(msg("fly-delete"))
        .color(Color::Danger)
        .requires_confirmation()
        .modal_heading(msg_with(
            "fly-delete-confirm",
            vec![
                ("resource_inline", inline_name(&label).into()),
                ("resource", label.into()),
            ],
        ))
        .modal_description(msg(consequence))
        .modal_submit_label(msg("fly-delete"))
        .modal_color(Color::Danger)
}

pub(crate) fn header_delete(label: String, recoverable: bool) -> Action {
    delete_confirm(label, recoverable).outline()
}
