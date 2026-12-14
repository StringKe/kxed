//! `ListSpec` 列白名单校验与 422 结构化字段错误构造辅助函数。

use kxed_core::{AppErr, FieldViolation, StatusCode};
use sea_orm::EntityTrait;
use std::str::FromStr;

pub(super) fn allowed<E: EntityTrait>(
    listed: &[&str],
    column: &str,
    field: &str,
) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    if !listed.contains(&column) {
        return Err(rejected(
            field,
            &format!("`{column}` is not listed for {field}"),
        ));
    }
    column_of::<E>(column, field)
}

pub(super) fn column_of<E: EntityTrait>(column: &str, field: &str) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    E::Column::from_str(column).map_err(|_| {
        AppErr::wiring(format!(
            "ListSpec names `{column}` for {field}, which is not a column of the entity"
        ))
    })
}

pub(super) fn refuse(condition: bool, field: &str, message: &str) -> Result<(), AppErr> {
    if condition {
        Err(rejected(field, message))
    } else {
        Ok(())
    }
}

pub(super) fn rejected(field: &str, message: &str) -> AppErr {
    AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, message.to_owned())
        .with_code(kxed_core::VALIDATION_FAILED)
        .with_violation(FieldViolation::new(
            field,
            "not_allowed",
            message.to_owned(),
        ))
}
