use crate::settings::events::SettingsEventBus;
use crate::settings::groups::store::{SettingsRow, SettingsStore};
use crate::settings::groups::{MAX_SETTINGS_BYTES, SettingsError, SettingsGroup};
use crate::settings::trace::record_op;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;
use tokio::sync::Mutex;

/// 进程内的设置快照与写入口，经 `AppCtxSettings` 使用。读取看最近一次重读的快照，服务进程每 `settings.refresh_interval` 重读一次。
pub(crate) struct Groups {
    store: Arc<dyn SettingsStore>,
    snapshot: RwLock<Option<Arc<Snapshot>>>,
    reload: Mutex<()>,
    event_bus: SettingsEventBus,
}

type Snapshot = HashMap<String, Stored>;

struct Stored {
    value: Value,
    version: i64,
}

impl Groups {
    #[cfg(test)]
    pub(crate) fn new(store: Arc<dyn SettingsStore>) -> Self {
        Self::with_event_bus(store, SettingsEventBus::new())
    }

    pub(crate) fn with_event_bus(
        store: Arc<dyn SettingsStore>,
        event_bus: SettingsEventBus,
    ) -> Self {
        Self {
            store,
            snapshot: RwLock::new(None),
            reload: Mutex::new(()),
            event_bus,
        }
    }

    pub(crate) async fn read<T: SettingsGroup>(&self) -> Result<(T, i64), SettingsError> {
        let started = Instant::now();
        let snapshot = match self.current_or_load().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                record_op("group.read", T::NAME, "load failed", started, "error", true);
                return Err(error);
            }
        };
        let Some(stored) = snapshot.get(T::NAME) else {
            record_op("group.read", T::NAME, "v0 (default)", started, "ok", false);
            return Ok((T::default(), 0));
        };
        record_op(
            "group.read",
            T::NAME,
            format!("v{}", stored.version),
            started,
            "ok",
            false,
        );
        Ok((decode::<T>(&stored.value), stored.version))
    }

    /// 写入以 `version` 为条件；重读失败不改变已确定的写入或冲突结果。
    /// 新值只按顶层键叠在这一版本的存储值上，`T` 不认识的顶层键（字段改名或删掉之前写下的）原样留着；
    /// 若存储中即将被覆盖的嵌套对象无法按 `T` 解析，拒绝保存并保留原版本。
    pub(crate) async fn save<T: SettingsGroup>(
        &self,
        value: Value,
        version: i64,
    ) -> Result<i64, SettingsError> {
        let started = Instant::now();
        let mut stored = match self.stored_at(T::NAME, version).await {
            Ok(stored) => stored,
            Err(error) => {
                record_op("group.save", T::NAME, "load failed", started, "error", true);
                return Err(error);
            }
        };
        let mut changed = Vec::new();
        if let Value::Object(fields) = value {
            let unreadable = unreadable_nested_fields::<T>(&stored, &fields);
            if !unreadable.is_empty() {
                record_op(
                    "group.save",
                    T::NAME,
                    "nested decode failed",
                    started,
                    "error",
                    true,
                );
                return Err(SettingsError::NestedDecodeFailed {
                    group: T::NAME.to_owned(),
                    fields: unreadable,
                });
            }
            changed = fields
                .iter()
                .filter(|(key, value)| stored.get(*key) != Some(*value))
                .map(|(key, _)| key.clone())
                .collect();
            changed.sort();
            stored.extend(fields);
        }
        let payload = serde_json::to_string(&stored)
            .map_err(|_| SettingsError::Storage("settings encoding failed".to_owned()))?;
        if payload.len() > MAX_SETTINGS_BYTES {
            record_op("group.save", T::NAME, "too large", started, "error", true);
            return Err(SettingsError::TooLarge(T::NAME.to_owned()));
        }
        let changed_for_event = changed.clone();
        let saved = self.store.save(T::NAME, payload, version, changed).await;
        // 重读失败保留旧快照，不能覆盖已确定的写入或冲突结果。
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, group = T::NAME, "settings saved but not reloaded yet");
        }
        match &saved {
            Ok(new_version) => {
                let key_count = changed_for_event.len();
                self.event_bus
                    .publish_setting_changed(T::NAME, changed_for_event, *new_version);
                record_op(
                    "group.save",
                    T::NAME,
                    format!("v{new_version} ({key_count} keys)"),
                    started,
                    "ok",
                    false,
                );
            }
            Err(SettingsError::VersionConflict(_)) => {
                record_op(
                    "group.save",
                    T::NAME,
                    format!("conflict at v{version}"),
                    started,
                    "conflict",
                    true,
                );
            }
            Err(_) => {
                record_op("group.save", T::NAME, "save failed", started, "error", true);
            }
        }
        saved
    }

    /// 重读整张表并换上新快照；重读串行进行，后完成的一次读到的不比先完成的旧。
    pub(crate) async fn refresh(&self) -> Result<(), SettingsError> {
        let _serial = self.reload.lock().await;
        let snapshot = from_rows(self.store.load().await?);
        *self
            .snapshot
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(snapshot));
        Ok(())
    }

    /// 版本 `version` 时存储的 JSON 对象；快照不是这一版时先重读，仍不是时条件写入必然冲突，返回空对象。
    async fn stored_at(
        &self,
        name: &str,
        version: i64,
    ) -> Result<Map<String, Value>, SettingsError> {
        if version == 0 {
            return Ok(Map::new());
        }
        let at = |snapshot: &Snapshot| match snapshot.get(name) {
            Some(Stored {
                value: Value::Object(fields),
                version: current,
            }) if *current == version => Some(fields.clone()),
            _ => None,
        };
        if let Some(fields) = self.current().as_deref().and_then(at) {
            return Ok(fields);
        }
        self.refresh().await?;
        Ok(self.current().as_deref().and_then(at).unwrap_or_default())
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
fn from_rows(rows: Vec<SettingsRow>) -> Snapshot {
    rows.into_iter()
        .map(|row| {
            let value = serde_json::from_str(&row.payload).unwrap_or_else(|_| {
                tracing::warn!(
                    group = row.name,
                    "stored settings are not JSON; reading the defaults until the next save"
                );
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

/// 存储的键叠在 `T::default()` 的 JSON 上再解析：新加的字段读到缺省值。整组解析不了时逐个键叠加，解析不了的键取缺省值并按字段告警，其余字段保留存储值，保存时不会被缺省值连带覆盖。
pub(crate) fn decode<T: SettingsGroup>(stored: &Value) -> T {
    let Value::Object(base) = serde_json::to_value(T::default()).unwrap_or(Value::Null) else {
        return serde_json::from_value(stored.clone()).unwrap_or_default();
    };
    let Value::Object(stored) = stored else {
        return T::default();
    };
    let mut merged = base.clone();
    merged.extend(
        stored
            .iter()
            .map(|(key, value)| (key.clone(), value.clone())),
    );
    if let Ok(value) = serde_json::from_value(Value::Object(merged)) {
        return value;
    }
    let mut readable = base;
    for (key, value) in stored {
        let mut candidate = readable.clone();
        candidate.insert(key.clone(), value.clone());
        if serde_json::from_value::<T>(Value::Object(candidate.clone())).is_ok() {
            readable = candidate;
        } else {
            tracing::warn!(
                group = T::NAME,
                field = key.as_str(),
                "a stored setting no longer matches its field; reading the default for it"
            );
        }
    }
    serde_json::from_value(Value::Object(readable)).unwrap_or_default()
}

/// 找出 `stored` 中本次保存会覆盖、且当前类型 `T` 无法解析的嵌套对象键。
/// 整组能正常解析时返回空；仅检查存储为 JSON 对象的键，不做递归合并。
fn unreadable_nested_fields<T: SettingsGroup>(
    stored: &Map<String, Value>,
    incoming: &Map<String, Value>,
) -> Vec<String> {
    if stored.is_empty() {
        return Vec::new();
    }
    let Value::Object(base) = serde_json::to_value(T::default()).unwrap_or(Value::Null) else {
        return Vec::new();
    };
    let mut merged = base.clone();
    merged.extend(
        stored
            .iter()
            .map(|(key, value)| (key.clone(), value.clone())),
    );
    if serde_json::from_value::<T>(Value::Object(merged)).is_ok() {
        return Vec::new();
    }
    let mut failed = Vec::new();
    for (key, value) in stored {
        if !value.is_object() || !incoming.contains_key(key) {
            continue;
        }
        let mut candidate = base.clone();
        candidate.insert(key.clone(), value.clone());
        if serde_json::from_value::<T>(Value::Object(candidate)).is_err() {
            failed.push(key.clone());
        }
    }
    failed.sort();
    failed
}
