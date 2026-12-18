//! `PageActions` 的页头与工具区排版：直接复用 `fly::resource::actions` 的 3 键上限、溢出「更多」菜单与危险分隔线引擎。

use super::PageActions;
use crate::fly::resource::actions::{
    build_header_control, pack_header_controls, HeaderControl, PageHeader,
};
use crate::sdui::{
    Closure, ClosureCtx, Link, RenderOperation, ResourcePage, Schema, SchemaNode, Viewer,
};
use serde_json::Value;
use std::collections::BTreeMap;

impl PageActions {
    /// 将已放行的页头动作挂载到 `ResourcePage` 页头。
    pub fn apply_to_page(&self, page: ResourcePage) -> ResourcePage {
        page.actions(self.controls("fly-page-header"))
    }

    /// 渲染页头/工具区动作节点列表（不含主链接）。
    pub fn controls(&self, menu_key: &str) -> Vec<SchemaNode> {
        self.controls_with_primary(None, menu_key)
    }

    /// 渲染带可选主链接的动作节点列表，超出上限时自动收进「更多」菜单，危险动作排在分隔线之后。
    pub fn controls_with_primary(&self, primary: Option<Link>, menu_key: &str) -> Vec<SchemaNode> {
        self.build_controls(primary, false, menu_key)
    }

    /// 渲染声明了 `.in_toolbar()` 的动作；没有放行项时返回 `None`。
    pub fn toolbar(&self) -> Option<Schema> {
        let controls = self.build_controls(None, true, "fly-page-toolbar");
        (!controls.is_empty()).then(|| Schema::new().components(controls))
    }

    fn build_controls(
        &self,
        primary: Option<Link>,
        toolbar: bool,
        menu_key: &str,
    ) -> Vec<SchemaNode> {
        let errors = BTreeMap::new();
        let viewer = self.viewer.clone().unwrap_or_else(Viewer::anonymous);
        let empty = Value::Null;
        let eval_ctx =
            ClosureCtx::for_render(&errors, &empty, &viewer, RenderOperation::Direct, false);
        let bound = self.bound_controls(&eval_ctx, toolbar);
        let header = PageHeader {
            primary,
            toggle: None,
            delete: None,
        };
        pack_header_controls(header, bound, &eval_ctx, None, menu_key, self.inline_limit)
    }

    fn bound_controls(
        &self,
        eval_ctx: &ClosureCtx<'_>,
        toolbar: bool,
    ) -> Vec<(bool, HeaderControl)> {
        let mut bound = Vec::new();
        for action in &self.actions {
            if action.is_in_toolbar() != toolbar || action.has_toggle() {
                continue;
            }
            if !self.allowed.contains(action.name()) || !action.is_rendered_in(eval_ctx) {
                continue;
            }
            let method = self.method_for(action.name());
            let key = self.action_key(action.name());
            let mut control = build_header_control(action, method, key, Vec::new(), None);
            // 可见性已按当前 viewer 求值，避免外层渲染上下文不同步导致菜单项被二次隐藏。
            control.chrome_mut().visible = Closure::value(true);
            bound.push((action.is_in_more_menu(), control));
        }
        bound
    }
}
