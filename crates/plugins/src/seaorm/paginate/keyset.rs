//! 游标里的列值与实体字段类型之间的转换。游标来自客户端，列值只有被排序列的字段类型接受后才进入 SQL 条件。

use kxed_core::{AppErr, Cursor, StatusCode, INVALID_PAGE};
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::{sea_value_to_json_value, SeaRc, ValueTuple};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ConnectionTrait, EntityTrait, IdenStatic, Identity, ModelTrait,
    Select, Value,
};
use serde_json::Value as Json;
use time::format_description::well_known::Rfc3339;
use time::format_description::FormatItem;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time};

/// 一行在排序列上的位置。时间值写成能原样解析回来的文本，其余按 SeaORM 的 JSON 表示。
/// `DateTime<Local>` 字段不能做排序列：换算本地时区对越界时刻会 panic，游标不为它生成候选。
pub(crate) fn position<E: EntityTrait>(row: &E::Model, columns: &[E::Column]) -> Cursor {
    Cursor::new(
        columns
            .iter()
            .map(|column| json(&row.get(*column)))
            .collect(),
    )
}

/// 列数或任一列值与排序列不符时是 400 `invalid_page`；`NULL` 没有先后，同样拒绝。
pub(crate) fn boundary<E: EntityTrait>(
    cursor: &Cursor,
    columns: &[E::Column],
) -> Result<ValueTuple, AppErr> {
    boundary_or::<E>(cursor, columns, mismatch)
}

/// 同 [`boundary`]，但允许调用方自定义不匹配时的错误（例如 procedure 列表沿用 422 `validation_failed`）。
pub(crate) fn boundary_or<E: EntityTrait>(
    cursor: &Cursor,
    columns: &[E::Column],
    on_mismatch: impl Fn() -> AppErr,
) -> Result<ValueTuple, AppErr> {
    let values = cursor.values();
    if values.len() != columns.len() {
        return Err(on_mismatch());
    }
    let mut typed = columns
        .iter()
        .zip(values)
        .map(|(column, value)| typed::<E>(*column, value).ok_or_else(&on_mismatch))
        .collect::<Result<Vec<_>, _>>()?;
    // SeaORM 的 `Cursor` 按列数匹配同一形状的 `ValueTuple`，形状不符时它 panic。
    Ok(match typed.len() {
        1 => ValueTuple::One(typed.remove(0)),
        2 => {
            let second = typed.remove(1);
            ValueTuple::Two(typed.remove(0), second)
        }
        3 => {
            let third = typed.remove(2);
            let second = typed.remove(1);
            ValueTuple::Three(typed.remove(0), second, third)
        }
        _ => ValueTuple::Many(typed),
    })
}

/// SeaORM 的 `Cursor` 要求列与边界值是同一形状：一、二、三列各有专用变体，其余用 `Many`；调用方保证至少一列。
pub(crate) fn identity<C: IdenStatic>(columns: &[C]) -> Identity {
    let iden = |column: &C| SeaRc::new(*column);
    match columns {
        [one] => Identity::Unary(iden(one)),
        [one, two] => Identity::Binary(iden(one), iden(two)),
        [one, two, three] => Identity::Ternary(iden(one), iden(two), iden(three)),
        many => Identity::Many(many.iter().map(iden).collect()),
    }
}

/// 共享的 Keyset 游标分页执行：多取一行判断下一页并生成下一页 `Cursor`。
pub(crate) async fn fetch_page<E, C>(
    select: Select<E>,
    db: &C,
    columns: &[E::Column],
    after: Option<ValueTuple>,
    limit: u64,
    descending: bool,
) -> Result<(Vec<E::Model>, Option<Cursor>), AppErr>
where
    E: EntityTrait,
    E::Model: Sync + 'static,
    C: ConnectionTrait,
{
    let mut cursor = select.cursor_by(identity(columns));
    if descending {
        cursor.desc();
    }
    if let Some(after) = after {
        cursor.after(after);
    }
    let mut rows = cursor.first(limit + 1).all(db).await?;
    let cap = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > cap;
    rows.truncate(cap);
    let next = rows
        .last()
        .filter(|_| more)
        .map(|row| position::<E>(row, columns));
    Ok((rows, next))
}

fn mismatch() -> AppErr {
    AppErr::new(
        StatusCode::BAD_REQUEST,
        "cursor does not match the sort columns",
    )
    .with_code(INVALID_PAGE)
    .with_detail("parameter", "after")
}

/// 字段类型由 `ActiveModel::try_set` 判定：它只接受与字段同一种 `Value`，候选里第一个被接受的就是字段的类型。
fn typed<E: EntityTrait>(column: E::Column, value: &Json) -> Option<Value> {
    candidates(value).into_iter().find_map(|candidate| {
        let mut probe = <E::ActiveModel as ActiveModelTrait>::default();
        probe.try_set(column, candidate).ok()?;
        match probe.get(column) {
            ActiveValue::Set(value) | ActiveValue::Unchanged(value) => Some(value),
            ActiveValue::NotSet => None,
        }
    })
}

fn candidates(value: &Json) -> Vec<Value> {
    match value {
        Json::Bool(flag) => vec![Value::from(*flag)],
        Json::Number(number) => numbers(number),
        Json::String(text) => texts(text),
        Json::Null | Json::Array(_) | Json::Object(_) => Vec::new(),
    }
}

fn numbers(number: &serde_json::Number) -> Vec<Value> {
    let mut values = Vec::new();
    if let Some(signed) = number.as_i64() {
        values.push(Value::from(signed));
        values.extend(i32::try_from(signed).ok().map(Value::from));
        values.extend(i16::try_from(signed).ok().map(Value::from));
        values.extend(i8::try_from(signed).ok().map(Value::from));
    }
    if let Some(unsigned) = number.as_u64() {
        values.push(Value::from(unsigned));
        values.extend(u32::try_from(unsigned).ok().map(Value::from));
        values.extend(u16::try_from(unsigned).ok().map(Value::from));
        values.extend(u8::try_from(unsigned).ok().map(Value::from));
    }
    if let Some(float) = number.as_f64() {
        values.push(Value::from(float));
        // f32 列的值经 f64 写进游标，窄化回去是同一个值。
        values.push(Value::from(float as f32));
    }
    values
}

fn texts(text: &str) -> Vec<Value> {
    let mut values = vec![Value::from(text.to_owned())];
    values.extend(text.parse::<Uuid>().ok().map(Value::from));
    values.extend(OffsetDateTime::parse(text, &Rfc3339).ok().map(Value::from));
    values.extend(PrimitiveDateTime::parse(text, &NAIVE).ok().map(Value::from));
    values.extend(Date::parse(text, &DAY).ok().map(Value::from));
    values.extend(Time::parse(text, &CLOCK).ok().map(Value::from));
    values
}

const NAIVE: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]");
const DAY: &[FormatItem<'static>] = format_description!("[year]-[month]-[day]");
const CLOCK: &[FormatItem<'static>] = format_description!("[hour]:[minute]:[second].[subsecond]");

/// 时刻与日期按 [`NAIVE`]、[`DAY`]、[`CLOCK`] 写出，带时区的用 `DateTimeUtc` 的 RFC 3339 文本；四种文本都能被 [`texts`] 解析回来。
pub(super) fn json(value: &Value) -> Json {
    match value {
        Value::TimeDateTimeWithTimeZone(Some(time)) => {
            Json::String(sea_orm::prelude::DateTimeUtc(*time).to_rfc3339_auto_si())
        }
        Value::TimeDateTime(Some(time)) => Json::String(time.format(&NAIVE).unwrap_or_default()),
        Value::TimeDate(Some(date)) => Json::String(date.format(&DAY).unwrap_or_default()),
        Value::TimeTime(Some(time)) => Json::String(time.format(&CLOCK).unwrap_or_default()),
        other => sea_value_to_json_value(other),
    }
}

#[cfg(test)]
mod tests {
    use super::{candidates, json};
    use sea_orm::Value;
    use time::format_description::well_known::Rfc3339;
    use time::macros::format_description;
    use time::{Date, PrimitiveDateTime, Time};

    /// 时间值经游标往返后还是同一个 `Value`：SQLite 按文本比较时间列，差一位小数就会错页。
    #[test]
    fn instants_round_trip_through_the_cursor_text() {
        let fixed = time::OffsetDateTime::parse("2026-10-13T08:30:00.123456789+08:00", &Rfc3339)
            .expect("a valid instant");
        let naive = PrimitiveDateTime::parse(
            "2026-10-13T08:30:00.5",
            format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]"),
        )
        .expect("a valid naive time");
        let date = Date::parse("2026-10-13", format_description!("[year]-[month]-[day]"))
            .expect("a valid date");
        let clock = Time::parse(
            "08:30:00.5",
            format_description!("[hour]:[minute]:[second].[subsecond]"),
        )
        .expect("a valid time");
        for value in [
            Value::from(fixed),
            Value::from(naive),
            Value::from(date),
            Value::from(clock),
        ] {
            let text = json(&value);
            assert!(candidates(&text).contains(&value), "{text} lost {value:?}");
        }
    }

    #[test]
    fn null_and_nested_values_have_no_candidate() {
        for value in [
            serde_json::Value::Null,
            serde_json::json!([1]),
            serde_json::json!({"id": 1}),
        ] {
            assert!(candidates(&value).is_empty(), "{value}");
        }
    }
}
