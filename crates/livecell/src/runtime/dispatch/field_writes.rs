use crate::runtime::PageState;
use crate::store::{FieldApply, FieldLimit};
use crate::{ComponentEvent, ComponentOperation, ComponentUpdate};
use serde_json::Value;

pub(in crate::runtime) struct AppliedOperation {
    pub apply: FieldApply,
    pub previous: Option<(String, Option<Value>)>,
    /// 落地的字段更新，路径已换成按位置的写法，`$field.*` 已换成写入后的取值：组件的写回只能与这种形态比较。
    pub delivered: Option<ComponentUpdate>,
}

/// 将单条客户端操作落地到 page field store，并在改写前采样旧展示值供服务端字段变化回调比对。
pub(in crate::runtime) fn apply_operation(
    page: &mut PageState,
    event: &mut ComponentEvent,
    limit: usize,
) -> Result<AppliedOperation, FieldLimit> {
    let limit = page.store_limit(event, limit);
    let component = &page.component;
    let load = || component.schema_state();
    let base = crate::store::CollectionBase::lazy(&load).with_collections(&page.collections);
    let (apply, previous) = crate::store::apply_field_operation_tracked(
        std::sync::Arc::make_mut(&mut page.field_store),
        &mut page.store_bytes,
        limit,
        event,
        &base,
    )?;
    let previous = (apply == FieldApply::Written)
        .then(|| {
            event
                .target
                .strip_prefix("field:")
                .map(|path| (path.to_owned(), previous))
        })
        .flatten();
    let delivered = match &event.operation {
        ComponentOperation::Update { value } if apply == FieldApply::Written => {
            Some(ComponentUpdate {
                path: event.target.clone(),
                value: value.clone(),
                part: None,
            })
        }
        _ => None,
    };
    Ok(AppliedOperation {
        apply,
        previous,
        delivered,
    })
}

/// `EventCtx::write_field` 的写入按 `field:` 更新落地；绑不上的写入整条丢弃，与客户端写入同一规则，只是不受只读锁定约束。
/// `delivered` 是同一条消息里已落地的字段更新。
pub(in crate::runtime) fn write_fields(
    page: &mut PageState,
    writes: Vec<(String, Value)>,
    delivered: &[ComponentUpdate],
    limit: usize,
) -> Result<(), FieldLimit> {
    for (path, value) in writes {
        page.resync_fields |= delivered
            .iter()
            .any(|update| replaces(update, &path, &value));
        let mut event = ComponentEvent {
            target: format!("field:{path}"),
            payload: serde_json::json!({"value": value}),
            operation: ComponentOperation::Update { value },
        };
        let limit = page.store_limit(&event, limit);
        let component = &page.component;
        let load = || component.schema_state();
        let base = crate::store::CollectionBase::lazy(&load)
            .with_collections(&page.collections)
            .trusted();
        crate::store::apply_field_operation_capped(
            std::sync::Arc::make_mut(&mut page.field_store),
            &mut page.store_bytes,
            limit,
            &mut event,
            &base,
        )?;
    }
    Ok(())
}

/// 写入是否动到了刚送达的取值：同一路径换了值，或其中一个是另一个的上层。
fn replaces(update: &ComponentUpdate, path: &str, value: &Value) -> bool {
    let Some(sent) = update.path.strip_prefix("field:") else {
        return false;
    };
    let inside = |outer: &str, inner: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.starts_with('.'))
    };
    if sent == path {
        update.value != *value
    } else {
        inside(sent, path) || inside(path, sent)
    }
}
