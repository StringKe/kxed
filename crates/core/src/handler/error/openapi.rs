//! `responses((status = 422, body = AppErr))` 用的 schema 就是 [`ErrorBody`] 派生的那一份，与线上编码同源。

use super::{AppErr, ErrorBody};
use std::borrow::Cow;
use utoipa::openapi::schema::Schema;
use utoipa::openapi::RefOr;
use utoipa::{PartialSchema, ToSchema};

impl PartialSchema for AppErr {
    fn schema() -> RefOr<Schema> {
        <ErrorBody as PartialSchema>::schema()
    }
}

impl ToSchema for AppErr {
    fn name() -> Cow<'static, str> {
        <ErrorBody as ToSchema>::name()
    }

    fn schemas(schemas: &mut Vec<(String, RefOr<Schema>)>) {
        <ErrorBody as ToSchema>::schemas(schemas);
    }
}
