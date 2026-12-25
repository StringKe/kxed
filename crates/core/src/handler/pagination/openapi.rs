//! `#[utoipa::path(params(PageQuery))]` 用的查询参数描述，范围与缺省和解析处同一组常量。

use super::{CursorQuery, DEFAULT_PER_PAGE, MAX_CURSOR_BYTES, MAX_PER_PAGE, PageQuery};
use utoipa::IntoParams;
use utoipa::openapi::path::{Parameter, ParameterBuilder, ParameterIn};
use utoipa::openapi::{ObjectBuilder, Required, Type};

impl IntoParams for PageQuery {
    fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
        vec![
            count("page", 1, None, "Page number, starting at 1"),
            count(
                "per_page",
                DEFAULT_PER_PAGE,
                Some(MAX_PER_PAGE),
                "Records per page",
            ),
        ]
    }
}

impl IntoParams for CursorQuery {
    fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
        let after = ObjectBuilder::new()
            .schema_type(Type::String)
            .max_length(Some(MAX_CURSOR_BYTES));
        vec![
            query(
                "after",
                after,
                "Cursor of the last record on the previous page (meta.next_cursor); omitted for the first page",
            ),
            count(
                "limit",
                DEFAULT_PER_PAGE,
                Some(MAX_PER_PAGE),
                "Records per page",
            ),
        ]
    }
}

fn count(name: &str, default: u64, maximum: Option<u64>, description: &str) -> Parameter {
    let schema = ObjectBuilder::new()
        .schema_type(Type::Integer)
        .minimum(Some(1_u64))
        .maximum(maximum)
        .default(Some(default.into()));
    query(name, schema, description)
}

fn query(name: &str, schema: ObjectBuilder, description: &str) -> Parameter {
    ParameterBuilder::new()
        .name(name)
        .parameter_in(ParameterIn::Query)
        .required(Required::False)
        .description(Some(description))
        .schema(Some(schema))
        .build()
}
