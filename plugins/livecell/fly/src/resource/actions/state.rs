use super::{ActionScope, ResourceAction};
use crate::{ResourceContract, ResourceError};
use kxed_livecell_sdui::{modal_scope, ComponentEvent, FormState, RenderContext, Viewer};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct ActionState {
    pub(super) actions: Vec<ResourceAction>,
    pub(super) allowed: BTreeMap<String, BTreeSet<Option<String>>>,
    pub(super) records: BTreeSet<String>,
    pub(super) bulk: bool,
    pub(super) forms: BTreeMap<String, FormState>,
}

impl ActionState {
    pub fn new(actions: Vec<ResourceAction>) -> Self {
        Self {
            actions,
            allowed: BTreeMap::new(),
            records: BTreeSet::new(),
            bulk: false,
            forms: BTreeMap::new(),
        }
    }

    pub async fn refresh<R: ResourceContract>(
        &mut self,
        resource: &R,
        viewer: &Viewer,
        records: impl IntoIterator<Item = String>,
        bulk: bool,
    ) -> Result<(), ResourceError> {
        let records: BTreeSet<String> = records.into_iter().collect();
        let mut allowed = BTreeMap::new();
        let mut keys = BTreeSet::new();
        for action in &self.actions {
            let mut grants = BTreeSet::new();
            match action.scope {
                ActionScope::Page => {
                    if resource
                        .authorize_action(viewer, &action.name, None)
                        .await?
                    {
                        grants.insert(None);
                        keys.insert(action.key(None));
                    }
                }
                ActionScope::Record | ActionScope::Bulk
                    if action.scope != ActionScope::Bulk || bulk =>
                {
                    for key in &records {
                        let id = key
                            .parse::<R::Id>()
                            .map_err(|_| ResourceError::failed("Invalid record id"))?;
                        if resource
                            .authorize_action(viewer, &action.name, Some(&id))
                            .await?
                        {
                            grants.insert(Some(key.clone()));
                            keys.insert(
                                action.key((action.scope == ActionScope::Record).then_some(key)),
                            );
                        }
                    }
                }
                _ => {}
            }
            if allowed.insert(action.name.clone(), grants).is_some() {
                return Err(ResourceError::failed("Duplicate resource action name"));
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

    pub fn capture(&self, context: &RenderContext<'_>) {
        for form in self.forms.values() {
            form.capture(context);
        }
    }

    pub fn clear(&mut self) {
        self.allowed.clear();
        self.records.clear();
        self.forms.clear();
    }
}
