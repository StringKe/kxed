//! 绑定 procedure 的 Resource action：放行按 procedure 的 `admit` 一页判一次，执行时按名字调用，记录身份只取页面核对过的快照 key，不从 modal 字段或按钮参数取。

use super::{ActionScope, ActionTarget};
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::{ProcedureRunner, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::fmt::Display;

#[derive(Clone, Copy)]
pub(super) struct Judge<'a> {
    pub(super) viewer: &'a Viewer,
    pub(super) runner: Option<&'a dyn ProcedureRunner>,
}

pub(super) fn missing_runner() -> ResourceError {
    ResourceError::failed("procedure actions need the ProcedureRunner that LivecellPlugin installs")
}

/// 快照 key 是字符串；能读成整数的按整数交给 procedure，与 `Found` 的数字 id 对上。
pub(super) fn key_value(key: &str) -> Value {
    key.parse::<i64>()
        .map(Value::from)
        .or_else(|_| key.parse::<u64>().map(Value::from))
        .unwrap_or_else(|_| Value::String(key.to_owned()))
}

impl Judge<'_> {
    /// 放行的 key：`Page` 是 `None`，`Record` 与 `Bulk` 是各自放行的记录。
    pub(super) async fn procedure(
        &self,
        procedure: &'static str,
        scope: ActionScope,
        records: &BTreeSet<String>,
        bulk: bool,
    ) -> Result<Vec<Option<String>>, ResourceError> {
        let runner = self.runner.ok_or_else(missing_runner)?;
        if scope == ActionScope::Page {
            let decided = runner
                .admit_many(self.viewer, procedure, Vec::new())
                .await?;
            return Ok(decided
                .first()
                .copied()
                .unwrap_or(false)
                .then_some(None)
                .into_iter()
                .collect());
        }
        if scope == ActionScope::Bulk && !bulk || records.is_empty() {
            return Ok(Vec::new());
        }
        let keys = records.iter().map(|key| key_value(key)).collect();
        let decided = runner.admit_many(self.viewer, procedure, keys).await?;
        Ok(records
            .iter()
            .zip(decided)
            .filter(|(_, allowed)| *allowed)
            .map(|(key, _)| Some(key.clone()))
            .collect())
    }
}

/// modal 提交面加上记录身份：记录身份在后写入，同名的 modal 字段被覆盖。
pub(super) fn input<I: Display>(data: Value, target: &ActionTarget<I>) -> Value {
    let mut input = match data {
        Value::Object(fields) => fields,
        _ => Map::new(),
    };
    match target {
        ActionTarget::Page => {}
        ActionTarget::Record(id) => {
            input.insert("id".to_owned(), key_value(&id.to_string()));
        }
        ActionTarget::Bulk(ids) => {
            input.insert(
                "ids".to_owned(),
                ids.iter().map(|id| key_value(&id.to_string())).collect(),
            );
        }
    }
    Value::Object(input)
}

pub(super) fn denied() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
}
