//! 内置的表格导出与导入。两者都是 `ActionScope::Page` 的 `ResourceAction`，可见与执行照常经 `authorize_action`；
//! 点击后列表页整页跳到 host 的 `{list}/export` 下载或 `{list}/import` 导入页，字节不经过 Livecell 连接。
//! `query_link` 则由浏览器直接打开应用自己的地址，同样不回传点击。

use super::header_control::HeaderControl;
use super::{ActionScope, ResourceAction};
use crate::fly::i18n::msg;
use crate::sdui::{Action, ClosureCtx, IntoClosure, Link, TableState, Text};

/// 非 `Custom` 的动作不经 `run_action`：导出与导入由列表页转成去 host 路由的整页跳转，`QueryLink` 直接渲染成链接。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActionKind {
    Custom,
    Export,
    Import,
    QueryLink,
}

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

impl ResourceAction {
    /// 渲染成在新标签页打开的链接：`url` 后接表格当前的筛选、搜索与排序，表格一变 `href` 跟着变，不带分页。
    /// 固定参数写在 `url` 的查询串里，闭包每次渲染求值，可以取当前时区。目标地址要自己复核权限。
    /// 只对 `ActionScope::Page` 有意义，其他范围调用直接 panic；没有表格的页面不显示。
    #[must_use]
    pub fn query_link(mut self, url: impl IntoClosure<String>) -> Self {
        assert!(
            self.scope == ActionScope::Page,
            "query_link() only applies to ActionScope::Page actions, `{}` is {:?}",
            self.name,
            self.scope
        );
        self.kind = ActionKind::QueryLink;
        self.query_link = Some(url.into_closure());
        self
    }

    /// 没有表格，或地址里的筛选快照已过期时是 `None`：少了条件的链接会指向整表。
    pub(crate) fn query_link_control(
        &self,
        table: Option<&TableState>,
        ctx: &ClosureCtx<'_>,
    ) -> Option<HeaderControl> {
        let base = self.query_link.as_ref()?.get(ctx);
        let url = table
            .filter(|table| !table.has_missing_filter_ref())?
            .url_with_query(&base);
        let mut link = Link::make("", url).button().external().open_in_new_tab();
        *link.chrome_mut() = self.resolved_chrome(self.action.chrome().clone());
        Some(HeaderControl::Link(Box::new(link)))
    }
}

fn builtin(name: &str, kind: ActionKind, label: &'static str) -> ResourceAction {
    let mut action = ResourceAction::new(name, ActionScope::Page)
        .configure(|action: Action| action.label(msg(label)));
    action.kind = kind;
    action
}
