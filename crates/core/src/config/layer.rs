use config::{Config, Map, Source, Value, ValueKind};
use serde_json::Value as Json;

/// `Config::try_from` 每写一个标量就重建整份 cache，规则表规模的配置会变成平方复杂度；这里一次转换成值树。
#[derive(Clone, Debug)]
struct JsonLayer(Map<String, Value>);

impl Source for JsonLayer {
    fn clone_into_box(&self) -> Box<dyn Source + Send + Sync> {
        Box::new(self.clone())
    }

    fn collect(&self) -> Result<Map<String, Value>, config::ConfigError> {
        Ok(self.0.clone())
    }
}

pub(super) fn json_layer(path: &str, value: Json) -> Result<Config, config::ConfigError> {
    let root = Map::from_iter([(path.to_owned(), convert(value))]);
    Config::builder().add_source(JsonLayer(root)).build()
}

fn convert(value: Json) -> Value {
    let kind = match value {
        Json::Null => ValueKind::Nil,
        Json::Bool(value) => ValueKind::Boolean(value),
        Json::Number(number) => match (number.as_u64(), number.as_i64()) {
            (Some(value), _) => ValueKind::U64(value),
            (None, Some(value)) => ValueKind::I64(value),
            (None, None) => ValueKind::Float(number.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(value) => ValueKind::String(value),
        Json::Array(values) => ValueKind::Array(values.into_iter().map(convert).collect()),
        Json::Object(entries) => ValueKind::Table(
            entries
                .into_iter()
                .map(|(key, value)| (key, convert(value)))
                .collect(),
        ),
    };
    Value::new(None, kind)
}
