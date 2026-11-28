//! Resource 自定义动作的槽位：一个 procedure 处理这个 Resource 的全部动作，放行按它的 `admit` 派生。

use super::procedures::{call, page};
use super::{ActionTarget, ResourceError};
use serde_json::{Map, Value};

/// 动作槽位的放行：有 `id` 时按记录绑定逐条判，没有时只判 procedure 整体可用。
pub(crate) async fn allowed(name: &'static str, id: Option<String>) -> Result<bool, ResourceError> {
    let owned = page()?;
    let procedures = owned.procedures();
    match id {
        Some(id) => Ok(procedures
            .admit_many(name, vec![Value::String(id)])
            .await?
            .first()
            .copied()
            .unwrap_or(false)),
        None => Ok(procedures.admit(name).await?),
    }
}

/// 动作目标拆成单条的 `id` 与批量的 `ids`。
pub(crate) fn target<I: ToString>(
    target: &ActionTarget<I>,
) -> (Option<String>, Option<Vec<String>>) {
    match target {
        ActionTarget::Page => (None, None),
        ActionTarget::Record(id) => (Some(id.to_string()), None),
        ActionTarget::Bulk(ids) => (
            None,
            Some(ids.iter().map(ToString::to_string).collect::<Vec<_>>()),
        ),
    }
}

/// 动作的 input：单条 `{ action, id }`，批量 `{ action, ids, data }`。
pub(crate) async fn run(
    name: &'static str,
    action: String,
    id: Option<String>,
    ids: Option<Vec<String>>,
    data: Value,
) -> Result<(), ResourceError> {
    let mut input = Map::new();
    input.insert("action".into(), action.into());
    if let Some(id) = id {
        input.insert("id".into(), id.into());
    }
    if let Some(ids) = ids {
        input.insert("ids".into(), ids.into());
    }
    if !data.is_null() {
        input.insert("data".into(), data);
    }
    call(name, Value::Object(input)).await.map(drop)
}
