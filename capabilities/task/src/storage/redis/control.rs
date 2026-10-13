use super::{record, scripts, RedisTaskStore};
use crate::storage::{expiry_millis, ControlKind, ControlRow, TaskStoreError};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

/// `:control` 里一行的值。`state` 与到期时刻按十进制文本存：Lua 的 cjson 把 JSON 数字解成 double，改写时会丢精度。
#[derive(Serialize, Deserialize)]
struct Stored {
    kind: i64,
    name: String,
    state: String,
    payload: String,
    #[serde(default)]
    until_unix_millis: String,
}

fn field(kind: ControlKind, name: &str) -> String {
    format!("{}:{name}", kind.code())
}

/// 本版本不认识的 kind 留给写入它的版本，返回 `None`。
fn decode(raw: &str) -> Result<Option<ControlRow>, TaskStoreError> {
    let stored: Stored = serde_json::from_str(raw).map_err(record::corrupt)?;
    let Some(kind) = ControlKind::from_code(stored.kind) else {
        return Ok(None);
    };
    Ok(Some(ControlRow {
        kind,
        name: stored.name,
        state: stored.state.parse().map_err(record::corrupt)?,
        payload: stored.payload,
        until_unix_millis: stored.until_unix_millis.parse().map_err(record::corrupt)?,
    }))
}

impl RedisTaskStore {
    pub(super) async fn read_control(&self) -> Result<Vec<ControlRow>, TaskStoreError> {
        let values: Vec<String> = self
            .eval(&scripts::CONTROL, "control_rows", json!({}), &[])
            .await?
            .convert()
            .map_err(record::corrupt)?;
        let mut rows = Vec::with_capacity(values.len());
        for raw in values {
            rows.extend(decode(&raw)?);
        }
        Ok(rows)
    }

    pub(super) async fn write_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), TaskStoreError> {
        row.validate()?;
        let expires_in = expiry_millis(expires_in)?.to_string();
        let stored = Stored {
            kind: row.kind.code(),
            state: row.state.to_string(),
            payload: row.payload,
            until_unix_millis: String::new(),
            name: row.name,
        };
        let request = json!({
            "field": field(row.kind, &stored.name), "row": stored, "expires_in": expires_in,
        });
        self.eval(&scripts::CONTROL, "control_put", request, &[])
            .await
            .map(drop)
    }

    pub(super) async fn remove_control(
        &self,
        kind: ControlKind,
        name: String,
    ) -> Result<(), TaskStoreError> {
        let request = json!({"field": field(kind, &name)});
        self.eval(&scripts::CONTROL, "control_delete", request, &[])
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_rows_round_trip_and_unknown_kinds_are_left_alone() {
        let raw = r#"{"kind":1,"name":"reports","state":"1","payload":"","until_unix_millis":"1700000000000"}"#;
        let row = decode(raw).unwrap().unwrap();
        assert_eq!(row.kind, ControlKind::QueuePause);
        assert_eq!((row.name.as_str(), row.state), ("reports", 1));
        assert_eq!(row.until_unix_millis, 1_700_000_000_000);
        let later = r#"{"kind":9,"name":"x","state":"0","payload":"","until_unix_millis":"0"}"#;
        assert_eq!(decode(later), Ok(None));
        assert_eq!(decode("{}"), Err(TaskStoreError::CorruptRecord));
        assert_eq!(field(ControlKind::QueueConcurrency, "mail"), "2:mail");
    }
}
