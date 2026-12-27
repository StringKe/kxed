use super::{FormScope, ResourceContract};
use crate::sdui::{PageLanguage, cell_text};
use serde_json::Value;

pub(super) fn default_record_label<R: ResourceContract + ?Sized>(
    record: &Value,
    page: &impl PageLanguage,
) -> String {
    for field in ["name", "title", "label", R::key_field()] {
        let text = cell_text(record.get(field));
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    R::localized_label(page)
}

pub(super) fn default_edit_record_value<R: ResourceContract + ?Sized>(
    resource: &R,
    record: &R::Record,
) -> Value {
    let mut projected = R::record_value(record);
    let raw = serde_json::to_value(record)
        .unwrap_or_else(|error| panic!("{} record cannot be serialized: {error}", R::label()));
    for name in resource.form_for(FormScope::Edit).field_names() {
        if crate::sdui::schema::dehydrate::get_path(&projected, &name).is_none()
            && let Some(carried) = crate::sdui::schema::dehydrate::get_path(&raw, &name)
        {
            crate::sdui::schema::dehydrate::set_path(&mut projected, &name, carried.clone());
        }
    }
    projected
}

pub(super) fn default_record_value<R: ResourceContract + ?Sized>(record: &R::Record) -> Value {
    let value = serde_json::to_value(record)
        .unwrap_or_else(|error| panic!("{} record cannot be serialized: {error}", R::label()));
    let mut projected = R::form().project(&value);
    let detail_declared = collect_detail_declared_fields::<R>();
    for name in R::infolist(&value)
        .entry_names()
        .into_iter()
        .chain(detail_declared.iter().map(String::as_str))
        .chain(R::detail_fields().iter().copied())
    {
        if let Some(carried) = crate::sdui::schema::dehydrate::get_path(&value, name) {
            crate::sdui::schema::dehydrate::set_path(&mut projected, name, carried.clone());
        }
    }
    if let Value::Object(fields) = &mut projected {
        for name in std::iter::once(R::key_field()).chain(R::version_field()) {
            if let Some(carried) = value.get(name) {
                fields.insert(name.to_owned(), carried.clone());
            }
        }
    }
    projected
}

/// 干跑 `R::detail(&empty)` 自动收集 `Infolist` 条目、`Entry::needs_fields` 与自定义组件 `projected_fields`。
/// 传入空对象确保不会在收集期读取原始记录敏感列；若业务 `detail()` 对空记录 panic，安全退化为空集合。
fn collect_detail_declared_fields<R: ResourceContract + ?Sized>() -> Vec<String> {
    let empty = Value::Object(serde_json::Map::new());
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::sdui::infolist::collect_declared_entry_names(|| {
            let _ = R::detail(&empty).render_to_string(&crate::sdui::ClosureCtx::empty());
        })
    }))
    .unwrap_or_default()
}

pub(super) fn default_record_id<R: ResourceContract + ?Sized>(record: &R::Record) -> R::Id {
    let value = R::record_value(record);
    let text = cell_text(value.get(R::key_field()));
    text.parse().unwrap_or_else(|_| {
        panic!(
            "{} record field `{}` is not a valid id: {text:?}",
            R::label(),
            R::key_field()
        )
    })
}

pub(super) async fn default_global_search<R: ResourceContract + ?Sized>(
    query: &crate::sdui::SearchQuery,
) -> Result<Option<Vec<R::Record>>, crate::fly::resource::ResourceError> {
    use crate::fly::resource::procedures as slots;
    let input = serde_json::json!({"search": query.term(), "per_page": query.limit().min(100)});
    let Some(name) = R::procedures().and_then(|procedures| procedures.search) else {
        return Ok(None);
    };
    let output = slots::call(name, input).await?;
    let rows = output
        .get("data")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    Ok(Some(slots::decode::<R, _>(rows, "search")?))
}

pub(super) async fn default_list_deleted<R: ResourceContract + ?Sized>(
    query: &crate::sdui::table::TableQuery,
) -> Result<crate::sdui::table::RecordPage, crate::fly::resource::ResourceError> {
    use crate::fly::resource::procedures::{self as slots, not_implemented};
    let slot = R::procedures().and_then(|procedures| procedures.list_deleted);
    match slot.map(|name| slots::records::<R>(name, true)) {
        Some(source) => Ok(source.load(query).await?),
        None => Err(not_implemented(&R::label(), "list_deleted", None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fly::resource::{ResourceAccess, ResourceReply};
    use crate::sdui::{Schema, TextInput, Viewer};
    use serde_json::json;

    struct Lead;

    impl ResourceContract for Lead {
        type Record = Value;
        type Id = String;

        fn label() -> String {
            "线索".to_string()
        }

        fn form() -> Schema {
            Schema::new().component(TextInput::make("name"))
        }

        fn detail_fields() -> &'static [&'static str] {
            &["has_contact", "profile.enriched"]
        }

        fn access(
            &self,
            _viewer: &Viewer,
            _id: Option<&Self::Id>,
        ) -> impl ResourceReply<ResourceAccess> {
            async { Ok(ResourceAccess::all()) }
        }
    }

    #[test]
    fn detail_fields_join_the_default_projection_and_other_columns_stay_out() {
        let record = json!({
            "id": 7,
            "name": "Ada",
            "has_contact": true,
            "profile": {"enriched": "yes", "secret": "x"},
            "internal_hash": "h"
        });
        let projected = default_record_value::<Lead>(&record);
        assert_eq!(projected["name"], json!("Ada"));
        assert_eq!(projected["has_contact"], json!(true));
        assert_eq!(projected["profile"]["enriched"], json!("yes"));
        assert!(projected.get("internal_hash").is_none());
        assert!(projected["profile"].get("secret").is_none());
    }
}
