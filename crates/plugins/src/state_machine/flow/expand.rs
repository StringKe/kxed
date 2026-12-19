use super::definition::{StepCtx, StepDef, StepDone, StepKind};
use super::error::FlowError;
use super::model::{FlowData, RunStatus, StepRecord, StepStatus};
use super::runner::Flow;
use crate::state_machine::TypedRecord;
use serde_json::Value;
use std::collections::BTreeSet;

impl Flow {
    pub(super) fn step_ctx(
        &self,
        rec: &TypedRecord<RunStatus, FlowData>,
        index: usize,
    ) -> Option<StepCtx> {
        let step = &rec.data.steps[index];
        let group = step.target.as_ref().map(|_| {
            step.id
                .split_once('/')
                .map(|(group, _)| group.to_owned())
                .unwrap_or_default()
        });
        let outputs = rec
            .data
            .steps
            .iter()
            .filter(|prev| prev.status == StepStatus::Succeeded)
            .map(|prev| (prev.id.clone(), prev.output.clone()))
            .collect();
        Some(StepCtx {
            run_id: rec.entity_id.clone(),
            step_id: step.id.clone(),
            step: step.step.clone(),
            target: step.target.clone(),
            attempt: 0,
            input: rec.data.input.clone(),
            group,
            outputs,
        })
    }

    /// 扇出步骤展开出每个目标的子步骤记录，插在发现步骤之后。
    pub(super) fn expand(
        &self,
        def: &StepDef,
        rec: &TypedRecord<RunStatus, FlowData>,
        index: usize,
        done: &StepDone,
    ) -> Result<Vec<StepRecord>, FlowError> {
        let StepKind::FanOut { children, .. } = &def.kind else {
            return Ok(Vec::new());
        };
        let targets = done
            .output
            .get("targets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut seen = BTreeSet::new();
        let mut records = Vec::new();
        for target in targets {
            let Some(target) = target.as_str() else {
                return Err(FlowError::InvalidDefinition(
                    "fan-out targets must be strings".to_owned(),
                ));
            };
            if target.is_empty() || target.contains('/') || target.len() > 100 {
                return Err(FlowError::InvalidDefinition(format!(
                    "fan-out target `{target}` must be 1..=100 bytes without `/`"
                )));
            }
            if !seen.insert(target.to_owned()) {
                return Err(FlowError::InvalidDefinition(format!(
                    "duplicate fan-out target `{target}`"
                )));
            }
            for child in children {
                let id = format!("{}/{target}/{}", def.name, child.name);
                records.push(child.record(id, Some(target.to_owned())));
            }
        }
        let _ = (rec, index);
        Ok(records)
    }
}
