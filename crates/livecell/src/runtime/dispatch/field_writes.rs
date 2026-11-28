use crate::runtime::PageState;
use crate::{ComponentEvent, ComponentOperation};

/// `EventCtx::write_field` 的写入按 `field:` 更新落地；绑不上的写入整条丢弃，与客户端写入同一规则，只是不受只读锁定约束。
pub(in crate::runtime) fn write_fields(
    page: &mut PageState,
    writes: Vec<(String, serde_json::Value)>,
    limit: usize,
) -> Result<(), crate::store::FieldLimit> {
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
