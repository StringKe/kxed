use super::{ActionScope, ResourceAction};
use crate::resource::access::{authorize_bounded, settle_row};
use crate::{ResourceContract, ResourceError, ResourceErrorKind};
use futures_util::FutureExt;
use kxed_livecell_sdui::{
    modal_scope, Catalog, ComponentEvent, FormState, Locale, MountCtx, Viewer,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) struct ActionState {
    pub(super) actions: Vec<ResourceAction>,
    pub(super) allowed: BTreeMap<String, BTreeSet<Option<String>>>,
    pub(super) records: BTreeSet<String>,
    pub(super) bulk: bool,
    pub(super) forms: BTreeMap<String, FormState>,
    /// 页面 mount 时协商出的语言与应用目录，事件里的通知按它们取文案。
    pub(super) locale: Locale,
    pub(super) catalog: Option<Arc<Catalog>>,
}

impl ActionState {
    pub fn new(actions: Vec<ResourceAction>) -> Self {
        Self {
            actions,
            allowed: BTreeMap::new(),
            records: BTreeSet::new(),
            bulk: false,
            forms: BTreeMap::new(),
            locale: Locale::en(),
            catalog: None,
        }
    }

    pub fn localize(&mut self, ctx: &MountCtx<'_>) {
        self.locale = ctx.locale().clone();
        self.catalog = ctx.catalog().cloned();
    }

    pub async fn refresh<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
    ) -> Result<(), ResourceError> {
        self.decide(resource, viewer, records, bulk, false).await
    }

    /// 列表页的行来自可能已过期的快照，某行的终局裁决只不授予该行动作，Page 动作的错误照常上抛。
    pub async fn refresh_rows<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        records: impl IntoIterator<Item = String>,
    ) -> Result<(), ResourceError> {
        self.decide(resource, viewer, records, true, true).await
    }

    async fn decide<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
        settle_rows: bool,
    ) -> Result<(), ResourceError> {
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
        for action in &self.actions {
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
                .authorize_action(viewer, &action.name, record.map(|(_, id)| id))
                .map(move |decision| {
                    if row {
                        settle_row(decision, false)
                    } else {
                        decision
                    }
                })
        }))
        .await?;
        let mut keys = BTreeSet::new();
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

    pub fn clear(&mut self) {
        self.allowed.clear();
        self.records.clear();
        self.forms.clear();
    }
}
