use crate::search::{FieldType, IndexSchema, SearchError};
use serde_json::{Map, Value};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;

pub(super) const KEY: &str = "_key";
pub(super) const VERSION: &str = "_version";
pub(super) const DELETED: &str = "_deleted";

/// n-gram 按字节切分，3 字节覆盖一个 CJK 字符；短于 3 字节的词不能用索引，退回扫描。
const TEXT_INDEX: &str = "TYPE ngrambf_v1(3, 8192, 3, 0) GRANULARITY 1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Column {
    pub(super) name: String,
    pub(super) kind: FieldType,
}

/// 标识符只允许 ASCII 字母、数字与下划线，拼进 SQL 时一律加反引号。
pub(super) fn ident(name: &str) -> Result<String, SearchError> {
    let valid = !name.is_empty()
        && name.len() <= 128
        && !name.starts_with(|character: char| character.is_ascii_digit())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if valid {
        Ok(format!("`{name}`"))
    } else {
        Err(SearchError::invalid(format!(
            "{name:?} is not a valid ClickHouse identifier"
        )))
    }
}

/// 表列是 schema 声明的全部字段；只作检索的字段未声明类型时按文本处理。
pub(super) fn declared(schema: &IndexSchema) -> Result<Vec<Column>, SearchError> {
    let fields = schema
        .searchable_fields()
        .iter()
        .chain(schema.filterable_fields())
        .chain(schema.sortable_fields())
        .chain(schema.aggregatable_fields());
    let mut columns: Vec<Column> = Vec::new();
    for field in fields {
        if columns.iter().any(|column| &column.name == field) {
            continue;
        }
        if matches!(field.as_str(), KEY | VERSION | DELETED) {
            return Err(SearchError::invalid(format!(
                "field {field} is reserved by the ClickHouse engine"
            )));
        }
        ident(field)?;
        let kind = match schema.field_type(field) {
            Some(kind) => kind,
            None if schema.searchable_fields().contains(field) => FieldType::Text,
            None => {
                return Err(SearchError::invalid(format!(
                    "field {field} needs a type for ClickHouse; declare it with IndexSchema::types"
                )));
            }
        };
        columns.push(Column {
            name: field.clone(),
            kind,
        });
    }
    Ok(columns)
}

/// 文本列不可空，缺失写空串，便于 n-gram 索引；其余列可空，聚合按 SQL 语义跳过 null。
pub(super) fn ddl_type(kind: FieldType) -> &'static str {
    match kind {
        FieldType::Text => "String",
        FieldType::Int => "Nullable(Int64)",
        FieldType::Float => "Nullable(Float64)",
        FieldType::Bool => "Nullable(Bool)",
        FieldType::Timestamp => "Nullable(DateTime64(3, 'UTC'))",
    }
}

/// `system.columns.type` 的写法与 `ddl_type` 一致时才认作同一类型。
pub(super) fn parse_type(ty: &str) -> Option<FieldType> {
    [
        FieldType::Text,
        FieldType::Int,
        FieldType::Float,
        FieldType::Bool,
        FieldType::Timestamp,
    ]
    .into_iter()
    .find(|kind| ddl_type(*kind) == ty)
}

pub(super) fn column_ddl(column: &Column) -> Result<String, SearchError> {
    Ok(format!(
        "{} {}",
        ident(&column.name)?,
        ddl_type(column.kind)
    ))
}

/// 检索按 `lowerUTF8(col) LIKE` 匹配，索引表达式必须与之相同才会被选用。
/// 返回值不含 `INDEX` 关键字，建表与 `ALTER TABLE ... ADD INDEX` 共用。
pub(super) fn text_index_ddl(schema: &IndexSchema, column: &Column) -> Option<String> {
    let searchable = schema.searchable_fields().contains(&column.name);
    (searchable && column.kind == FieldType::Text).then(|| {
        format!(
            "`kxed_text_{name}` lowerUTF8(`{name}`) {TEXT_INDEX}",
            name = column.name
        )
    })
}

/// DateTime64 的 basic 输入格式，不依赖 `date_time_input_format` 设置。
pub(super) fn timestamp(text: &str) -> Option<String> {
    let at = OffsetDateTime::parse(text, &Rfc3339)
        .ok()?
        .to_offset(time::UtcOffset::UTC);
    at.format(format_description!(
        "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond digits:3]"
    ))
    .ok()
}

/// 一行 `JSONEachRow`；墓碑行只携带 key、版本与删除标记，其余列取默认值。
pub(super) fn row(
    columns: &[Column],
    key: &str,
    version: u64,
    document: Option<&Map<String, Value>>,
) -> Result<Map<String, Value>, String> {
    let mut row = Map::with_capacity(columns.len() + 3);
    row.insert(KEY.to_owned(), Value::from(key));
    row.insert(VERSION.to_owned(), Value::from(version));
    row.insert(
        DELETED.to_owned(),
        Value::from(u8::from(document.is_none())),
    );
    for column in columns {
        let value = document.and_then(|document| document.get(&column.name));
        row.insert(column.name.clone(), cell(column, value)?);
    }
    Ok(row)
}

fn cell(column: &Column, value: Option<&Value>) -> Result<Value, String> {
    let value = value.filter(|value| !value.is_null());
    let converted = match (column.kind, value) {
        (FieldType::Text, None) => Some(Value::from("")),
        (FieldType::Text, Some(Value::String(text))) => Some(Value::from(text.as_str())),
        (FieldType::Text, Some(other @ (Value::Number(_) | Value::Bool(_)))) => {
            Some(Value::from(other.to_string()))
        }
        (_, None) => Some(Value::Null),
        (FieldType::Int, Some(value)) => value.as_i64().map(Value::from),
        (FieldType::Float, Some(value)) => value.as_f64().map(Value::from),
        (FieldType::Bool, Some(Value::Bool(flag))) => Some(Value::from(*flag)),
        (FieldType::Timestamp, Some(Value::String(text))) => timestamp(text).map(Value::from),
        _ => None,
    };
    converted.ok_or_else(|| format!("field {} does not match its declared type", column.name))
}
