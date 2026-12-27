//! 事实行解码与方言文本转换辅助：支持常见整数、布尔与可空列，无法解码时报错并指出列名。

use super::FactRecord;
use super::source_spec::FactSourceSpec;
use crate::rollups::clock::{UtcDay, micros_to_datetime};
use crate::rollups::error::RollupError;
use sea_orm::{DbBackend, QueryResult};
use serde_json::Value as JsonValue;

pub(super) fn decode_fact_row(
    row: &QueryResult,
    fact_name: &str,
    spec: &FactSourceSpec,
) -> Result<FactRecord, RollupError> {
    let map_err = |error: sea_orm::DbErr| RollupError::database("decode fact row", &error);
    let source_id: String = row.try_get("", "source_id").map_err(map_err)?;
    let member_id: String = row.try_get("", "member_id").map_err(map_err)?;
    let updated_us: i64 = row.try_get("", "updated_at").map_err(map_err)?;
    let occurred_us: i64 = row.try_get("", "occurred_at").map_err(map_err)?;
    let amount = match spec.amount_column.as_deref() {
        Some(col) => decode_optional_amount(row, fact_name, col)?,
        None => None,
    };
    let currency = match spec.currency_column.as_deref() {
        Some(col) => decode_optional_currency(row, fact_name, col)?,
        None => None,
    };
    let voided = match spec.voided_column.as_deref() {
        Some(col) => decode_voided(row, fact_name, col)?,
        None => false,
    };
    let updated_at = micros_to_datetime(updated_us);
    let occurred_at = micros_to_datetime(occurred_us);
    Ok(FactRecord {
        fact: fact_name.to_owned(),
        source_id,
        member_id,
        occurred_at,
        updated_at,
        business_day: UtcDay::from_datetime(occurred_at),
        business_line: spec.business_line.clone(),
        amount,
        currency,
        voided,
        attributes: JsonValue::Object(Default::default()),
        version: spec.version,
    })
}

fn decode_optional_amount(
    row: &QueryResult,
    fact_name: &str,
    column: &str,
) -> Result<Option<i64>, RollupError> {
    let first_err = match row.try_get::<Option<i64>>("", "amount") {
        Ok(val) => return Ok(val),
        Err(err) => err,
    };
    if let Ok(val) = row.try_get::<Option<i32>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<i16>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<i8>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<u32>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<u16>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<u8>>("", "amount") {
        return Ok(val.map(i64::from));
    }
    if let Ok(val) = row.try_get::<Option<u64>>("", "amount") {
        return match val {
            Some(raw) => i64::try_from(raw).map(Some).map_err(|_| {
                RollupError::Storage(format!(
                    "failed to decode fact `{fact_name}` amount column `{column}`: value {raw} overflows i64"
                ))
            }),
            None => Ok(None),
        };
    }
    Err(RollupError::Storage(format!(
        "failed to decode fact `{fact_name}` amount column `{column}`: unsupported or incompatible column type ({first_err})"
    )))
}

fn decode_optional_currency(
    row: &QueryResult,
    fact_name: &str,
    column: &str,
) -> Result<Option<String>, RollupError> {
    row.try_get::<Option<String>>("", "currency")
        .map_err(|err| {
            RollupError::Storage(format!(
                "failed to decode fact `{fact_name}` currency column `{column}`: {err}"
            ))
        })
}

fn decode_voided(row: &QueryResult, fact_name: &str, column: &str) -> Result<bool, RollupError> {
    let first_err = match row.try_get::<Option<bool>>("", "voided") {
        Ok(val) => return Ok(val.unwrap_or(false)),
        Err(err) => err,
    };
    if let Ok(val) = row.try_get::<Option<i64>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<i32>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<i16>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<i8>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<u64>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<u32>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<u16>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    if let Ok(val) = row.try_get::<Option<u8>>("", "voided") {
        return Ok(val.unwrap_or(0) != 0);
    }
    Err(RollupError::Storage(format!(
        "failed to decode fact `{fact_name}` voided column `{column}`: unsupported or incompatible column type ({first_err})"
    )))
}

pub(super) fn cast_text_expr(backend: DbBackend, expr: &str) -> String {
    match backend {
        DbBackend::MySql => format!("CAST({expr} AS CHAR CHARACTER SET utf8mb4)"),
        DbBackend::Postgres | DbBackend::Sqlite => format!("CAST({expr} AS TEXT)"),
        _ => format!("CAST({expr} AS TEXT)"),
    }
}

pub(super) fn text_order_expr(backend: DbBackend, expr: &str) -> String {
    match backend {
        DbBackend::MySql => {
            format!("CAST({expr} AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_bin")
        }
        DbBackend::Postgres => format!("CAST({expr} AS TEXT) COLLATE \"C\""),
        DbBackend::Sqlite => format!("CAST({expr} AS TEXT) COLLATE BINARY"),
        _ => format!("CAST({expr} AS TEXT)"),
    }
}

pub(super) fn text_param_expr(backend: DbBackend, placeholder: &str) -> String {
    match backend {
        DbBackend::MySql => {
            format!("CAST({placeholder} AS CHAR CHARACTER SET utf8mb4) COLLATE utf8mb4_bin")
        }
        DbBackend::Postgres => format!("CAST({placeholder} AS TEXT) COLLATE \"C\""),
        DbBackend::Sqlite => format!("CAST({placeholder} AS TEXT) COLLATE BINARY"),
        _ => format!("CAST({placeholder} AS TEXT)"),
    }
}
