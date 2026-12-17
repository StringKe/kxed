use crate::runtime::PageState;
use crate::store::{FieldApply, FieldLimit};
use crate::{ComponentEvent, ComponentOperation};
use serde_json::Value;

pub(in crate::runtime) struct AppliedOperation {
    pub apply: FieldApply,
    pub previous: Option<(String, Option<Value>)>,
}

/// 将单条客户端操作落地到 page field store，并在改写前采样旧展示值供服务端字段变化回调比对。
pub(in crate::runtime) fn apply_operation(
    page: &mut PageState,
    event: &mut ComponentEvent,
    limit: usize,
) -> Result<AppliedOperation, FieldLimit> {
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
    Ok(AppliedOperation { apply, previous })
}

/// `EventCtx::write_field` 的写入按 `field:` 更新落地；绑不上的写入整条丢弃，与客户端写入同一规则，只是不受只读锁定约束。
pub(in crate::runtime) fn write_fields(
    page: &mut PageState,
    writes: Vec<(String, Value)>,
    limit: usize,
) -> Result<(), FieldLimit> {
    for (path, value) in writes {
        let mut event = ComponentEvent {
            target: format!("field:{path}"),
            payload: serde_json::json!({"value": value}),
            operation: ComponentOperation::Update { value },
        };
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
