//! 脱离 `ResourceContract` 的页头与工具区动作控制器：与 `ActionState` 共用页头 3 键上限、溢出「更多」、
//! 危险分隔线、Popconfirm、Modal 独立作用域校验与错误回显内核。

mod backend;
mod dispatch;
mod render;

pub use dispatch::{PageActionOutcome, PageActionPhase, PendingPageAction, ValidatedPageAction};

use crate::fly::authorize_bounded;
use crate::fly::resource::actions::{
    HEADER_ACTION_LIMIT, Judge, RawActionTarget, action_key_for_namespace, method_for_namespace,
};
use crate::fly::{ActionScope, ResourceAction, ResourceError};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FormState, ProcedureRunner, Viewer, modal_field,
    modal_scope,
};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

/// 独立页面级动作控制器：默认 fail-closed，未通过 `refresh` 或 `allow_all` 放行的动作既不渲染也拒绝执行。
pub struct PageActions {
    pub(super) actions: Vec<ResourceAction>,
    pub(super) allowed: BTreeSet<String>,
    pub(super) viewer: Option<Viewer>,
    pub(super) namespace: Option<String>,
    pub(super) forms: BTreeMap<String, FormState>,
    pub(super) previews: BTreeMap<String, ValidatedPageAction>,
    pub(super) inline_limit: usize,
}

impl PageActions {
    /// 构造页面动作控制器；仅接受 `ActionScope::Page` 动作，非页面级动作立即报错避免静默丢弃。
    pub fn new(actions: Vec<ResourceAction>) -> Self {
        for action in &actions {
            assert!(
                action.scope() == ActionScope::Page,
                "PageActions only accepts ActionScope::Page actions, `{}` is {:?}",
                action.name(),
                action.scope()
            );
        }
        Self {
            actions,
            allowed: BTreeSet::new(),
            viewer: None,
            namespace: None,
            forms: BTreeMap::new(),
            previews: BTreeMap::new(),
            inline_limit: HEADER_ACTION_LIMIT,
        }
    }

    /// 隔离同页多个动作栏的 wire 方法名与 Modal 表单作用域。
    #[must_use]
    pub fn with_namespace(mut self, ns: impl Into<String>) -> Self {
        let ns = ns.into();
        self.namespace = (!ns.is_empty()).then_some(ns);
        self
    }

    /// 调整平铺动作上限，默认与 Resource 页头一致（3 个）。
    #[must_use]
    pub fn with_inline_limit(mut self, limit: usize) -> Self {
        self.inline_limit = limit;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn has_allowed(&self) -> bool {
        !self.allowed.is_empty()
    }

    /// 列出所有通过 `.run(procedure)` 绑定的 procedure 名称，供面板注册期校验。
    pub fn bound_procedures(&self) -> Vec<&'static str> {
        self.actions
            .iter()
            .filter_map(ResourceAction::bound_procedure)
            .collect()
    }

    pub fn method_for(&self, action: &str) -> String {
        method_for_namespace(self.namespace.as_deref(), action)
    }

    pub fn action_key(&self, action: &str) -> String {
        action_key_for_namespace(self.namespace.as_deref(), action, None)
    }

    pub fn matches_target(&self, target: &str) -> bool {
        self.actions.iter().any(|action| {
            let method = self.method_for(action.name());
            target == method
                || (action.has_preview()
                    && (target == ResourceAction::preview_method(&method)
                        || target == ResourceAction::preview_back_method(&method)))
        })
    }

    /// 合并从 Schema 收集到的页面级嵌入动作（按名称去重，已声明动作优先）。
    pub fn merge_actions(&mut self, extra: Vec<ResourceAction>) {
        let mut existing: BTreeSet<String> =
            self.actions.iter().map(|a| a.name().to_owned()).collect();
        for action in extra {
            if action.scope() == ActionScope::Page && existing.insert(action.name().to_owned()) {
                self.actions.push(action);
            }
        }
    }

    /// 并发裁决所有声明的页面动作并维护 Modal 独立表单状态；遇到重复动作名直接返回错误。
    pub async fn refresh<F, Fut>(
        &mut self,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
        authorize: F,
    ) -> Result<(), ResourceError>
    where
        F: Fn(&str) -> Fut,
        Fut: Future<Output = Result<bool, ResourceError>>,
    {
        let mut seen = BTreeSet::new();
        for action in &self.actions {
            if !seen.insert(action.name().to_owned()) {
                return Err(ResourceError::failed("Duplicate page action name"));
            }
        }
        let judge = Judge { viewer, runner };
        let empty_records = BTreeSet::new();
        let mut allowed = BTreeSet::new();
        let mut custom = Vec::new();
        let mut backends = Vec::new();
        for action in &self.actions {
            if let Some(procedure) = action.bound_procedure() {
                let granted = judge
                    .procedure(procedure, ActionScope::Page, &empty_records, false)
                    .await?;
                if !granted.is_empty() {
                    allowed.insert(action.name().to_owned());
                }
            } else if let Some(backend) = action.backend() {
                backends.push((action.name(), backend.clone()));
            } else {
                custom.push(action.name());
            }
        }
        let (decisions, op_decisions) = tokio::try_join!(
            authorize_bounded(custom.iter().map(|name| authorize(name))),
            authorize_bounded(backends.iter().map(|(_, backend)| {
                let target = RawActionTarget::Page;
                async move { backend.authorize(viewer, &target).await }
            })),
        )?;
        for (name, granted) in custom.into_iter().zip(decisions) {
            if granted {
                allowed.insert(name.to_owned());
            }
        }
        for ((name, _), granted) in backends.into_iter().zip(op_decisions) {
            if granted {
                allowed.insert(name.to_owned());
            }
        }
        self.sync_grants(viewer, allowed);
        Ok(())
    }

    /// 当页面级授权已经覆盖全部自定义动作时显式放行（procedure 与自包含 `OperationAction` 仍需走 `refresh`）。
    pub fn allow_all(&mut self, viewer: &Viewer) {
        let allowed = self
            .actions
            .iter()
            .filter(|action| action.bound_procedure().is_none() && action.backend().is_none())
            .map(|action| action.name().to_owned())
            .collect();
        self.sync_grants(viewer, allowed);
    }

    /// 认领 Modal 表单字段更新或弹窗关闭事件；字段变化或关闭弹窗时清空该动作挂起的预览态与 `$confirm`。
    pub fn apply(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> bool {
        if let ComponentOperation::Update { value } = &event.operation
            && crate::sdui::value::boolean_state(Some(value)) == Some(false)
            && let Some(key) = self
                .forms
                .keys()
                .find(|key| {
                    event.target.strip_prefix("field:") == Some(modal_open_field(key).as_str())
                })
                .cloned()
        {
            let had_preview = self.previews.remove(&key).is_some();
            let has_confirm = ctx
                .fields()
                .field_store()
                .get(modal_scope(&key))
                .and_then(|scope| scope.get("$confirm"))
                .is_some_and(|v| !v.is_null());
            if had_preview || has_confirm {
                ctx.write_field(modal_field(&key, "$confirm"), serde_json::Value::Null);
            }
            return true;
        }
        let mut matched_key = None;
        for (key, form) in &mut self.forms {
            if form.apply(event, ctx.fields()) {
                matched_key = Some(key.clone());
                break;
            }
        }
        if let Some(key) = matched_key {
            if self.previews.remove(&key).is_some() {
                ctx.write_field(modal_field(&key, "$confirm"), serde_json::Value::Null);
            }
            return true;
        }
        false
    }

    pub fn clear(&mut self) {
        self.allowed.clear();
        self.viewer = None;
        self.forms.clear();
        self.previews.clear();
    }

    fn sync_grants(&mut self, viewer: &Viewer, allowed: BTreeSet<String>) {
        let keys: BTreeSet<String> = allowed.iter().map(|name| self.action_key(name)).collect();
        self.forms.retain(|key, _| keys.contains(key));
        self.previews.retain(|key, _| keys.contains(key));
        for key in keys {
            self.forms
                .entry(key.clone())
                .or_insert_with(|| FormState::scoped(modal_scope(&key)));
        }
        self.allowed = allowed;
        self.viewer = Some(viewer.clone());
    }
}

impl Default for PageActions {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}
