//! `responses((status = 422, body = AppErr))` 用的错误体描述，字段与 `json_response` 写出的一致。

use super::AppErr;
use std::borrow::Cow;
use utoipa::openapi::schema::{ArrayBuilder, ObjectBuilder, Schema, Type};
use utoipa::openapi::RefOr;
use utoipa::{PartialSchema, ToSchema};

impl PartialSchema for AppErr {
    fn schema() -> RefOr<Schema> {
        let violation = ObjectBuilder::new()
            .property("field", text())
            .property("rule", text())
            .property(
                "params",
                ObjectBuilder::new().additional_properties(Some(text())),
            )
            .property("message", text())
            .required("field")
            .required("rule")
            .required("params")
            .required("message");
        ObjectBuilder::new()
            .description(Some("Error body. Without a code, detail or field errors the response is the plain-text message instead."))
            .property("error", text().description(Some("Machine-readable error code, for example invalid_page")))
            .property("message", text())
            .property("fields", ObjectBuilder::new().additional_properties(Some(ArrayBuilder::new().items(text()))))
            .property("violations", ArrayBuilder::new().items(violation))
            .additional_properties(Some(text()))
            .required("message")
            .into()
    }
}

impl ToSchema for AppErr {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed("AppErr")
    }
}

fn text() -> ObjectBuilder {
    ObjectBuilder::new().schema_type(Type::String)
}
