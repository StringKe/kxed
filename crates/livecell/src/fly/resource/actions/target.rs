//! 动作目标解析与选中集合校验：统一约束记录 ID 必须命中页面可信快照，拒绝越界/重复/伪造参数。

use super::backend::RawActionTarget;
use super::{ActionScope, ActionState, ActionTarget, ResourceAction};
use crate::fly::{ResourceContract, ResourceError, ResourceErrorKind};
use crate::sdui::table::MAX_PER_PAGE;
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) type TargetResolution<I> = (ActionTarget<I>, String, Option<String>);

impl ActionState {
    pub(super) fn target<R: ResourceContract>(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection: Option<&[String]>,
    ) -> Result<TargetResolution<R::Id>, ResourceError> {
        match (action.scope, params, selection) {
            (ActionScope::Page, [], _) => Ok((
                ActionTarget::Page,
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [Value::String(raw)], _) => {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    None,
                ))
            }
            (ActionScope::Record, [Value::String(raw), _], _) if action.toggle.is_some() => {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    None,
                ))
            }
            (ActionScope::Record, [Value::String(raw), Value::String(selected)], _)
                if action.value_field.is_some() || action.effective_modal().is_none() =>
            {
                let id = self.record_id::<R>(raw)?;
                Ok((
                    ActionTarget::Record(id),
                    self.action_key(&action.name, Some(raw)),
                    Some(selected.clone()),
                ))
            }
            (ActionScope::Bulk, [], Some(selection)) if self.bulk => Ok((
                ActionTarget::Bulk(self.selected_ids::<R>(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [], Some(selection)) if self.bulk && action.also_bulk => Ok((
                ActionTarget::Bulk(self.selected_ids::<R>(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            _ => Err(Self::denied()),
        }
    }

    fn selected_ids<R: ResourceContract>(
        &self,
        selection: &[String],
    ) -> Result<Vec<R::Id>, ResourceError> {
        if selection.is_empty() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            ));
        }
        if selection.len() > MAX_PER_PAGE as usize {
            return Err(Self::denied());
        }
        let mut seen = BTreeSet::new();
        let mut ids = Vec::with_capacity(selection.len());
        for raw in selection {
            if !seen.insert(raw) {
                return Err(Self::denied());
            }
            ids.push(self.record_id::<R>(raw)?);
        }
        Ok(ids)
    }

    pub(super) fn raw_target(
        &self,
        action: &ResourceAction,
        params: &[Value],
        selection: Option<&[String]>,
    ) -> Result<(RawActionTarget, String, Option<String>), ResourceError> {
        match (action.scope, params, selection) {
            (ActionScope::Page, [], _) => Ok((
                RawActionTarget::Page,
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [Value::String(raw)], _) if self.records.contains(raw) => Ok((
                RawActionTarget::Record(raw.clone()),
                self.action_key(&action.name, Some(raw)),
                None,
            )),
            (ActionScope::Record, [Value::String(raw), _], _)
                if action.toggle.is_some() && self.records.contains(raw) =>
            {
                Ok((
                    RawActionTarget::Record(raw.clone()),
                    self.action_key(&action.name, Some(raw)),
                    None,
                ))
            }
            (ActionScope::Record, [Value::String(raw), Value::String(selected)], _)
                if (action.value_field.is_some() || action.effective_modal().is_none())
                    && self.records.contains(raw) =>
            {
                Ok((
                    RawActionTarget::Record(raw.clone()),
                    self.action_key(&action.name, Some(raw)),
                    Some(selected.clone()),
                ))
            }
            (ActionScope::Bulk, [], Some(selection)) if self.bulk => Ok((
                RawActionTarget::Bulk(self.raw_selected_ids(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            (ActionScope::Record, [], Some(selection)) if self.bulk && action.also_bulk => Ok((
                RawActionTarget::Bulk(self.raw_selected_ids(selection)?),
                self.action_key(&action.name, None),
                None,
            )),
            _ => Err(Self::denied()),
        }
    }

    fn raw_selected_ids(&self, selection: &[String]) -> Result<Vec<String>, ResourceError> {
        if selection.is_empty() {
            return Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            ));
        }
        if selection.len() > MAX_PER_PAGE as usize {
            return Err(Self::denied());
        }
        let mut seen = BTreeSet::new();
        let mut ids = Vec::with_capacity(selection.len());
        for raw in selection {
            if !seen.insert(raw) || !self.records.contains(raw) {
                return Err(Self::denied());
            }
            ids.push(raw.clone());
        }
        Ok(ids)
    }
}

pub(super) fn raw_target_of<I: std::fmt::Display>(target: &ActionTarget<I>) -> RawActionTarget {
    match target {
        ActionTarget::Page => RawActionTarget::Page,
        ActionTarget::Record(id) => RawActionTarget::Record(id.to_string()),
        ActionTarget::Bulk(ids) => {
            RawActionTarget::Bulk(ids.iter().map(ToString::to_string).collect())
        }
    }
}
