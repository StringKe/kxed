use crate::store::{Row, SettingsRows};
use crate::{SettingsError, SettingsGroup, MAX_SETTINGS_BYTES};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use tokio::sync::Mutex;

/// 进程内的设置快照与写入口，经 `AppCtxSettings` 使用。读取看最近一次重读的快照，服务进程每 `settings.refresh_interval` 重读一次。
pub(crate) struct Groups {
    rows: SettingsRows,
    snapshot: RwLock<Option<Arc<Snapshot>>>,
    reload: Mutex<()>,
}

type Snapshot = HashMap<String, Stored>;

struct Stored {
    value: Value,
    version: i64,
}

impl Groups {
    pub(crate) fn new(rows: SettingsRows) -> Self {
        Self {
            rows,
            snapshot: RwLock::new(None),
            reload: Mutex::new(()),
        }
    }

    pub(crate) async fn read<T: SettingsGroup>(&self) -> Result<(T, i64), SettingsError> {
        let snapshot = self.current_or_load().await?;
        let Some(stored) = snapshot.get(T::NAME) else {
            return Ok((T::default(), 0));
        };
        Ok((decode::<T>(&stored.value), stored.version))
    }

    /// 写入以 `version` 为条件；冲突时先重读，调用方随后读到的就是赢下的那一次写入。
    pub(crate) async fn save<T: SettingsGroup>(
        &self,
        value: Value,
        version: i64,
    ) -> Result<i64, SettingsError> {
        let payload = serde_json::to_string(&value)
            .map_err(|_| SettingsError::Storage("settings encoding failed".to_owned()))?;
        if payload.len() > MAX_SETTINGS_BYTES {
            return Err(SettingsError::TooLarge(T::NAME.to_owned()));
        }
        let saved = self.rows.save(T::NAME, payload, version).await;
        // 写入已经有结论：重读失败只让本进程晚一个间隔看到，不能把已提交的写入或冲突报成别的错误。
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, group = T::NAME, "settings saved but not reloaded yet");
        }
        saved
    }

    /// 重读整张表并换上新快照；重读串行进行，后完成的一次读到的不比先完成的旧。
    pub(crate) async fn refresh(&self) -> Result<(), SettingsError> {
        let _serial = self.reload.lock().await;
        let snapshot = from_rows(self.rows.load().await?);
        *self
            .snapshot
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(snapshot));
        Ok(())
    }

    /// 命令进程启动时不读表，第一次读取时才读。
    async fn current_or_load(&self) -> Result<Arc<Snapshot>, SettingsError> {
        if let Some(current) = self.current() {
            return Ok(current);
        }
        self.refresh().await?;
        Ok(self.current().unwrap_or_default())
    }

    fn current(&self) -> Option<Arc<Snapshot>> {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// 解析失败的行保留版本、取值记为 `null`，读取时回到缺省值，下一次保存覆盖它。
fn from_rows(rows: Vec<Row>) -> Snapshot {
    rows.into_iter()
        .map(|row| {
            let value = serde_json::from_str(&row.payload).unwrap_or_else(|_| {
                tracing::warn!(group = row.name, "stored settings are not JSON; reading the defaults until the next save");
                Value::Null
            });
            let stored = Stored {
                value,
                version: row.version,
            };
            (row.name, stored)
        })
        .collect()
}

/// 存储的键叠在 `T::default()` 的 JSON 上再解析：新加的字段读到缺省值，解析不了时整组读缺省值并告警。
pub(crate) fn decode<T: SettingsGroup>(stored: &Value) -> T {
    let mut merged = serde_json::to_value(T::default()).unwrap_or(Value::Null);
    if let (Value::Object(base), Value::Object(stored)) = (&mut merged, stored) {
        for (key, value) in stored {
            base.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(merged).unwrap_or_else(|_| {
        tracing::warn!(group = T::NAME, "stored settings no longer match the group; reading the defaults until the next save");
        T::default()
    })
}
