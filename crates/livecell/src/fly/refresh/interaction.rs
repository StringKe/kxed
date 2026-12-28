//! 服务端交互忙态判定：避免后台自动刷新打断正在进行的筛选草稿、两步预览、弹窗或抽屉。

use crate::EventCtx;
use crate::sdui::DRAWER_FIELD_ROOT;
use crate::sdui::value::boolean_state;
use serde_json::Value;

const MODAL_OPEN_PREFIX: &str = "$ui:modal:";

pub(crate) fn is_user_interacting(
    ctx: &EventCtx<'_>,
    has_drafts: bool,
    has_previews: bool,
) -> bool {
    if has_drafts || has_previews {
        return true;
    }
    let Some(root) = ctx.field_store().as_object() else {
        return false;
    };
    let modal_open = root.iter().any(|(key, value)| {
        key.starts_with(MODAL_OPEN_PREFIX) && boolean_state(Some(value)) == Some(true)
    });
    if modal_open {
        return true;
    }
    root.get(DRAWER_FIELD_ROOT)
        .and_then(Value::as_object)
        .is_some_and(|drawers| {
            drawers
                .values()
                .any(|value| boolean_state(Some(value)) == Some(true))
        })
}
