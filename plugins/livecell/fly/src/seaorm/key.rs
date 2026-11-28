use super::EntityKey;
use sea_orm::{sea_query::FromValueTuple, EntityTrait, ModelTrait};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, str::FromStr};

/// 复合主键保留类型与顺序，不能用字符串拼接分隔符来区分各个分量。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecordKey<T>(pub T);

impl<T: Serialize> fmt::Display for RecordKey<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match serde_json::to_value(&self.0).map_err(|_| fmt::Error)? {
            Value::String(value) => formatter.write_str(&value),
            value => write!(formatter, "{value}"),
        }
    }
}

impl<T: DeserializeOwned + Serialize> FromStr for RecordKey<T> {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let value = serde_json::from_value(Value::String(raw.to_string()))
            .or_else(|_| serde_json::from_str(raw))
            .map(Self)
            .map_err(|_| "Invalid record key".to_string())?;
        if value.to_string() != raw {
            return Err("Non-canonical record key".to_string());
        }
        Ok(value)
    }
}

pub fn record_key<E: EntityTrait>(model: &E::Model) -> RecordKey<EntityKey<E>> {
    RecordKey(EntityKey::<E>::from_value_tuple(
        model.get_primary_key_value(),
    ))
}
