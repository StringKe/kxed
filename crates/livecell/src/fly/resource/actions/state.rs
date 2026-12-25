use super::procedure::Judge;
use super::{ActionKind, ActionScope, ResourceAction};
use crate::fly::resource::access::{authorize_bounded, settle_row};
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FormState, ProcedureRunner, Viewer, modal_field,
    modal_scope,
};
use futures_util::FutureExt;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub(super) struct PendingActionPreview {
    pub data: Value,
    pub success_message: String,
}

pub(crate) struct ActionState {
    pub(super) actions: Vec<ResourceAction>,
    pub(super) allowed: BTreeMap<String, BTreeSet<Option<String>>>,
    pub(super) records: BTreeSet<String>,
    pub(super) record_values: BTreeMap<String, Value>,
    pub(super) viewer: Option<Viewer>,
    pub(super) namespace: Option<String>,
    pub(super) bulk: bool,
    pub(super) forms: BTreeMap<String, FormState>,
    pub(super) previews: BTreeMap<String, PendingActionPreview>,
    pub(super) row_inline_limit: usize,
}

pub(crate) fn method_for_namespace(namespace: Option<&str>, action: &str) -> String {
    match namespace {
        Some(ns) if !ns.is_empty() => format!("fly_action:{ns}:{action}"),
        _ => format!("$resource.action.{action}"),
    }
}

pub(crate) fn action_key_for_namespace(
    namespace: Option<&str>,
    action: &str,
    record: Option<&str>,
) -> String {
    match (namespace, record) {
        (Some(ns), Some(id)) if !ns.is_empty() => format!("fly-action:{ns}:{action}:{id}"),
        (Some(ns), None) if !ns.is_empty() => format!("fly-action:{ns}:{action}"),
        (_, Some(id)) => format!("$resource.action.{action}:{id}"),
        (_, None) => format!("$resource.action.{action}"),
    }
}

impl ActionState {
    /// 新建、详情与编辑页：导出与导入只属于列表页，这里不出现也不裁决；这些页没有表格工具条，`in_toolbar` 的动作回到页头。
    pub fn new(actions: Vec<ResourceAction>) -> Self {
        let custom = actions
            .into_iter()
            .filter(|action| action.kind == ActionKind::Custom)
            .map(|mut action| {
                action.in_toolbar = false;
                action
            })
            .collect();
        Self::for_list(custom)
    }

    pub fn for_list(actions: Vec<ResourceAction>) -> Self {
        Self {
            actions,
            allowed: BTreeMap::new(),
            records: BTreeSet::new(),
            record_values: BTreeMap::new(),
            viewer: None,
            namespace: None,
            bulk: false,
            forms: BTreeMap::new(),
            previews: BTreeMap::new(),
            row_inline_limit: 2,
        }
    }

    #[must_use]
    pub fn with_row_inline_limit(mut self, limit: usize) -> Self {
        self.row_inline_limit = limit;
        self
    }

    /// 隔离同页多个子表或嵌入视图的动作 wire 方法名与表单作用域 key。
    #[must_use]
    pub fn with_namespace(mut self, ns: impl Into<String>) -> Self {
        let ns = ns.into();
        self.namespace = (!ns.is_empty()).then_some(ns);
        self
    }

    pub fn method_for(&self, action: &str) -> String {
        method_for_namespace(self.namespace.as_deref(), action)
    }

    pub fn action_key(&self, action: &str, record: Option<&str>) -> String {
        action_key_for_namespace(self.namespace.as_deref(), action, record)
    }

    pub fn set_record_values(&mut self, values: impl IntoIterator<Item = (String, Value)>) {
        self.record_values = values.into_iter().collect();
    }

    #[allow(dead_code)]
    pub(crate) fn record_values_mut(&mut self) -> &mut BTreeMap<String, Value> {
        &mut self.record_values
    }

    /// `runner` 是页面 ctx 的 `procedures().ok().map(|p| p.runner())`，绑定 procedure 的动作用它判放行。
    pub async fn refresh<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
    ) -> Result<(), ResourceError> {
        self.decide(resource, Judge { viewer, runner }, records, bulk, false)
            .await
    }

    /// 列表页的行来自可能已过期的快照，某行的终局裁决只不授予该行动作，Page 动作的错误照常上抛。
    pub async fn refresh_rows<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        runner: Option<&dyn ProcedureRunner>,
        records: impl IntoIterator<Item = String>,
    ) -> Result<(), ResourceError> {
        self.decide(resource, Judge { viewer, runner }, records, true, true)
            .await
    }

    async fn decide<R: ResourceContract>(
        &mut self,
        resource: &R,
        judge: Judge<'_>,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
        settle_rows: bool,
    ) -> Result<(), ResourceError> {
        let viewer = judge.viewer;
        let mut allowed: BTreeMap<String, BTreeSet<Option<String>>> = BTreeMap::new();
        for action in &self.actions {
            if allowed
                .insert(action.name.clone(), BTreeSet::new())
                .is_some()
            {
                return Err(ResourceError::failed("Duplicate resource action name"));
            }
        }
        let records: BTreeSet<String> = records.into_iter().collect();
        let ids = records
            .iter()
            .map(|key| {
                let id = key.parse::<R::Id>().map_err(|_| {
                    ResourceError::builtin(ResourceErrorKind::Failed, "fly-error-record-id")
                })?;
                Ok((key, id))
            })
            .collect::<Result<Vec<_>, ResourceError>>()?;
        let mut checks = Vec::new();
        let mut keys = BTreeSet::new();
        for action in &self.actions {
            if let Some(procedure) = action.procedure {
                let granted = judge
                    .procedure(procedure, action.scope, &records, bulk)
                    .await?;
                for key in granted {
                    let scoped = key
                        .as_deref()
                        .filter(|_| action.scope == ActionScope::Record);
                    keys.insert(self.action_key(&action.name, scoped));
                    if action.also_bulk {
                        keys.insert(self.action_key(&action.name, None));
                    }
                    if let Some(grants) = allowed.get_mut(&action.name) {
                        grants.insert(key);
                    }
                }
                continue;
            }
            match action.scope {
                ActionScope::Page => checks.push((action, None)),
                ActionScope::Record | ActionScope::Bulk
                    if action.scope != ActionScope::Bulk || bulk =>
                {
                    checks.extend(ids.iter().map(|(key, id)| (action, Some((*key, id)))));
                }
                _ => {}
            }
        }
        // 各 (动作, 记录) 裁决互相独立，限量并发发起，既不按乘积串行等待，也不一次占满连接池。
        let decisions = authorize_bounded(checks.iter().map(|(action, record)| {
            let row = settle_rows && record.is_some();
            resource
                .authorize_action(viewer, action.authorize_name(), record.map(|(_, id)| id))
                .map(move |decision| {
                    if row {
                        settle_row(decision, false)
                    } else {
                        decision
                    }
                })
        }))
        .await?;
        for ((action, record), granted) in checks.into_iter().zip(decisions) {
            if !granted {
                continue;
            }
            let key = record.map(|(key, _)| key.as_str());
            let scoped = key.filter(|_| action.scope == ActionScope::Record);
            keys.insert(self.action_key(&action.name, scoped));
            // 批量栏上的 `also_bulk` 调用不带行键，弹窗表单登记在不带行键的 key 下。
            if action.also_bulk {
                keys.insert(self.action_key(&action.name, None));
            }
            if let Some(grants) = allowed.get_mut(&action.name) {
                grants.insert(key.map(str::to_string));
            }
        }
        self.forms.retain(|key, _| keys.contains(key));
        self.previews.retain(|key, _| keys.contains(key));
        for key in keys {
            self.forms
                .entry(key.clone())
                .or_insert_with(|| FormState::scoped(modal_scope(&key)));
        }
        self.allowed = allowed;
        self.records = records;
        self.record_values
            .retain(|key, _| self.records.contains(key));
        self.viewer = Some(viewer.clone());
        self.bulk = bulk;
        Ok(())
    }

    pub fn apply(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> bool {
        if let ComponentOperation::Update { value } = &event.operation {
            if crate::sdui::value::boolean_state(Some(value)) == Some(false) {
                if let Some(key) = self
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
                        ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
                    }
                    return true;
                }
            }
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
                ctx.write_field(modal_field(&key, "$confirm"), Value::Null);
            }
            return true;
        }
        false
    }

    /// `actions()` 声明的内置导出/导入动作；按触发事件目标匹配。
    pub(crate) fn declared_transfer(&self, target: &str) -> Option<&ResourceAction> {
        self.actions.iter().find(|action| {
            matches!(action.kind, ActionKind::Export | ActionKind::Import)
                && self.method_for(&action.name) == target
        })
    }

    /// 页面级权限不够时收回一个已放行的 Page 动作，例如没有 `Create` 时的导入。
    pub(crate) fn withhold(&mut self, kind: ActionKind) {
        for action in self.actions.iter().filter(|action| action.kind == kind) {
            if let Some(keys) = self.allowed.get_mut(&action.name) {
                keys.clear();
            }
        }
    }

    pub fn clear(&mut self) {
        self.allowed.clear();
        self.records.clear();
        self.record_values.clear();
        self.viewer = None;
        self.forms.clear();
        self.previews.clear();
    }

    pub(super) fn record_id<R: ResourceContract>(&self, raw: &str) -> Result<R::Id, ResourceError> {
        if !self.records.contains(raw) {
            return Err(Self::denied());
        }
        let id = raw.parse::<R::Id>().map_err(|_| Self::denied())?;
        if id.to_string() != raw {
            return Err(Self::denied());
        }
        Ok(id)
    }

    /// 带 Fly 目录条目，通知时按事件的 page locale 显示。
    pub(super) fn denied() -> ResourceError {
        ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
    }
}
