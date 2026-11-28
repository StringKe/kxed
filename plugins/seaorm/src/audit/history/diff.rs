//! 变化列、整行快照与主键文本：只看业务列，九个审计列由日志行自己的操作者与时刻表达。

use super::super::Audited;
use sea_orm::sea_query::{sea_value_to_json_value, ValueTuple};
use sea_orm::{
    ActiveModelTrait, ActiveValue, EntityTrait, IdenStatic, Iterable, ModelTrait,
    PrimaryKeyToColumn, Value,
};
use serde_json::{json, Map, Value as Json};

/// 写进 `changes` 列的三部分：脱敏列只出现在 `redacted` 里，不带值。
#[derive(Default)]
pub(super) struct Changes {
    before: Map<String, Json>,
    after: Map<String, Json>,
    redacted: Vec<String>,
}

impl Changes {
    pub(super) fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty() && self.redacted.is_empty()
    }

    pub(super) fn into_json(self) -> Json {
        json!({ "before": self.before, "after": self.after, "redacted": self.redacted })
    }
}

/// 提取 update 中显式赋值且与存量列值不同的业务列。
pub(super) fn changed<A>(model: &A, before_row: &<A::Entity as EntityTrait>::Model) -> Changes
where
    A: ActiveModelTrait,
    A::Entity: Audited,
{
    let mut changes = Changes::default();
    for column in business_columns::<A::Entity>() {
        let ActiveValue::Set(new) = model.get(column) else {
            continue;
        };
        let previous = before_row.get(column);
        if previous == new {
            continue;
        }
        let name = column.as_str().to_owned();
        if redacted::<A::Entity>(column) {
            changes.redacted.push(name);
        } else {
            changes
                .before
                .insert(name.clone(), sea_value_to_json_value(&previous));
            changes.after.insert(name, sea_value_to_json_value(&new));
        }
    }
    changes
}

/// 同一行在批量 UPDATE 前后的读数里值不同的业务列；赋值可以是任意表达式，新值只能从写后回读得到。
pub(super) fn between<E: Audited>(old: &E::Model, new: &E::Model) -> Changes {
    let mut changes = Changes::default();
    for column in business_columns::<E>() {
        let (previous, next) = (old.get(column), new.get(column));
        if previous == next {
            continue;
        }
        let name = column.as_str().to_owned();
        if redacted::<E>(column) {
            changes.redacted.push(name);
        } else {
            changes
                .before
                .insert(name.clone(), sea_value_to_json_value(&previous));
            changes.after.insert(name, sea_value_to_json_value(&next));
        }
    }
    changes
}

/// 删除前的整行业务列，放在 `before` 里。
pub(super) fn snapshot<E: Audited>(row: &E::Model) -> Changes {
    let mut changes = Changes::default();
    for column in business_columns::<E>() {
        let name = column.as_str().to_owned();
        if redacted::<E>(column) {
            changes.redacted.push(name);
        } else {
            changes
                .before
                .insert(name, sea_value_to_json_value(&row.get(column)));
        }
    }
    changes
}

pub(super) fn row_key<E: EntityTrait>(row: &E::Model) -> String {
    let values = E::PrimaryKey::iter().map(|key| row.get(key.into_column()));
    key_text(values.collect())
}

pub(super) fn tuple_key(tuple: ValueTuple) -> String {
    key_text(tuple.into_iter().collect())
}

/// 单列主键写成它的文本（字符串不带引号），复合主键写成各列文本的 JSON 数组。
fn key_text(values: Vec<Value>) -> String {
    match values.as_slice() {
        [single] => value_text(single),
        many => Json::from(many.iter().map(value_text).collect::<Vec<_>>()).to_string(),
    }
}

/// 一个列值的文本，字符串不带引号；主键与租户列写入和查询都经它，同一个值得到同一段文本。
pub(super) fn value_text(value: &Value) -> String {
    match sea_value_to_json_value(value) {
        Json::String(text) => text,
        other => other.to_string(),
    }
}

fn business_columns<E: Audited>() -> impl Iterator<Item = E::Column> {
    let columns = E::COLUMNS;
    let audit: Vec<&'static str> = columns
        .created()
        .into_iter()
        .chain(columns.updated())
        .chain(columns.deleted())
        .map(|column| column.as_str())
        .collect();
    E::Column::iter().filter(move |column| !audit.contains(&column.as_str()))
}

fn redacted<E: Audited>(column: E::Column) -> bool {
    E::is_encrypted(column)
        || E::REDACTED
            .iter()
            .any(|hidden| hidden.as_str() == column.as_str())
}
