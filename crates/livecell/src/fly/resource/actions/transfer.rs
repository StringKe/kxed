//! 内置的表格导出与导入。两者都是 `ActionScope::Page` 的 `ResourceAction`，可见与执行照常经 `authorize_action`；
//! 点击后列表页整页跳到 host 的 `{list}/export` 下载或 `{list}/import` 导入页，字节不经过 Livecell 连接。

use super::{ActionKind, ActionScope, ResourceAction};
use crate::fly::i18n::msg;
use crate::sdui::{Action, Text};

/// `authorize_action` 收到的动作名。
pub(crate) const EXPORT: &str = "export";
pub(crate) const IMPORT: &str = "import";

/// 导出当前筛选、排序与搜索下的表格，见 `plugins/livecell/fly/docs/FLY.md` 的「导出与导入」。
pub struct ExportAction;

impl ExportAction {
    /// 动作名是 `export`；`authorize_action(viewer, "export", None)` 放行且列表放行 `List` 时页头出现「导出」，
    /// 链上 `.in_toolbar()` 则改放表格工具条，如 `ExportAction::make().in_toolbar()`。
    pub fn make() -> ResourceAction {
        builtin(EXPORT, ActionKind::Export, "fly-export")
    }

    /// 导出为指定格式（如 `"xlsx"`），沿用 `"export"` 权限裁决，点击跳往 `{list}/export?...&format=<format>`。
    pub fn with_format(format: &str, label: impl Into<Text>) -> ResourceAction {
        let format_id = format.trim().to_ascii_lowercase();
        let name = format!("{EXPORT}-{format_id}");
        let label = label.into();
        let mut action = ResourceAction::new(name, ActionScope::Page)
            .configure(|action: Action| action.label(label));
        action.kind = ActionKind::Export;
        action.export_format = Some(format_id);
        action
    }
}

/// 从表格文件逐行新建记录，见 `plugins/livecell/fly/docs/FLY.md` 的「导出与导入」。
pub struct ImportAction;

impl ImportAction {
    /// 动作名是 `import`；`authorize_action(viewer, "import", None)` 放行且列表放行 `Create` 时页头出现「导入」，`.in_toolbar()` 同样适用。
    pub fn make() -> ResourceAction {
        builtin(IMPORT, ActionKind::Import, "fly-import")
    }
}

fn builtin(name: &str, kind: ActionKind, label: &'static str) -> ResourceAction {
    let mut action = ResourceAction::new(name, ActionScope::Page)
        .configure(|action: Action| action.label(msg(label)));
    action.kind = kind;
    action
}
