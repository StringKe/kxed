use super::procedure::Judge;
use super::{ActionKind, ActionScope, ResourceAction};
use crate::fly::resource::access::{authorize_bounded, settle_row};
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::{modal_scope, ComponentEvent, FormState, ProcedureRunner, Viewer};
use futures_util::FutureExt;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct ActionState {
    pub(super) actions: Vec<ResourceAction>,
    pub(super) allowed: BTreeMap<String, BTreeSet<Option<String>>>,
    pub(super) records: BTreeSet<String>,
    pub(super) bulk: bool,
    pub(super) forms: BTreeMap<String, FormState>,
}

impl ActionState {
    /// 新建、详情与编辑页：导出与导入只属于列表页，这里不出现也不裁决。
    pub fn new(actions: Vec<ResourceAction>) -> Self {
        let custom = actions
            .into_iter()
            .filter(|action| action.kind == ActionKind::Custom)
            .collect();
        Self::for_list(custom)
    }

    pub fn for_list(actions: Vec<ResourceAction>) -> Self {
        Self {
            actions,
            allowed: BTreeMap::new(),
            records: BTreeSet::new(),
            bulk: false,
            forms: BTreeMap::new(),
        }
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
                    keys.insert(action.key(scoped));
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
            keys.insert(action.key(scoped));
            if let Some(grants) = allowed.get_mut(&action.name) {
                grants.insert(key.map(str::to_string));
            }
        }
        self.forms.retain(|key, _| keys.contains(key));
        for key in keys {
            self.forms
                .entry(key.clone())
                .or_insert_with(|| FormState::scoped(modal_scope(&key)));
        }
        self.allowed = allowed;
        self.records = records;
        self.bulk = bulk;
        Ok(())
    }

    pub fn apply(&mut self, event: &ComponentEvent) -> bool {
        self.forms.values_mut().any(|form| form.apply(event))
    }

    /// `actions()` 声明的内置导出/导入动作；按触发事件目标匹配。
    pub(crate) fn declared_transfer(&self, target: &str) -> Option<&ResourceAction> {
        self.actions.iter().find(|action| {
            matches!(action.kind, ActionKind::Export | ActionKind::Import)
                && action.method() == target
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
        self.forms.clear();
    }
}
