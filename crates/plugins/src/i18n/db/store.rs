use super::event::TranslationUpdated;
use super::schema::{LOCALE_BYTES, MESSAGE_KEY_BYTES, TRANSLATIONS_TABLE};
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, Value,
};
use arc_swap::ArcSwap;
use kxed_i18n::{validate_message_ftl, I18n, I18nError, Locale, OverlayCatalog};
use kxed_runtime::event::EventService;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// 数据库中的单条动态翻译覆盖记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationEntry {
    pub locale: String,
    pub message_key: String,
    pub value: String,
    pub updated_at: i64,
}

/// 数据库动态覆盖翻译的运行期句柄：基于 `ArcSwap<OverlayCatalog>` 提供无锁热读，变更落库后即时更新本地并经 Fabric 全节点广播刷新。
/// 多站点场景下表结构保持 `(locale, message_key)` 兼容，动态覆盖层作用于全局公共词库（站点未覆写的公共 key 自动继承数据库动态覆盖）。
pub struct DynamicTranslations {
    db: Arc<DatabaseConnection>,
    i18n: Arc<I18n>,
    overlay: ArcSwap<OverlayCatalog>,
    events: Option<Arc<EventService>>,
}

impl DynamicTranslations {
    pub fn new(
        db: Arc<DatabaseConnection>,
        i18n: Arc<I18n>,
        events: Option<Arc<EventService>>,
    ) -> Self {
        let initial = Arc::new(OverlayCatalog::new(i18n.shared_catalog()));
        Self {
            db,
            i18n,
            overlay: ArcSwap::from(initial),
            events,
        }
    }

    /// 无锁获取当前生效的 [`OverlayCatalog`] 快照。
    pub fn snapshot(&self) -> Arc<OverlayCatalog> {
        self.overlay.load_full()
    }

    /// 写入或覆盖一条动态翻译：落库前强校验 BCP 47 标签与 FTL 语法，拒绝损坏文案写入数据库。
    pub async fn upsert(&self, locale: &str, key: &str, value: &str) -> Result<(), I18nError> {
        let parsed = Locale::parse(locale)?;
        if parsed.as_str().len() > LOCALE_BYTES {
            return Err(I18nError::InvalidLocale(parsed.to_string()));
        }
        if key.is_empty() || key.len() > MESSAGE_KEY_BYTES {
            return Err(I18nError::Syntax {
                locale: parsed.to_string(),
                errors: format!("message key length must be within 1..={MESSAGE_KEY_BYTES}"),
            });
        }
        validate_message_ftl(&parsed, key, value)?;

        let sql = match self.backend() {
            DbBackend::MySql => format!(
                "INSERT INTO {TRANSLATIONS_TABLE} (locale, message_key, value, updated_at) \
                 VALUES (?, ?, ?, ?) \
                 ON DUPLICATE KEY UPDATE value = VALUES(value), updated_at = VALUES(updated_at)"
            ),
            _ => format!(
                "INSERT INTO {TRANSLATIONS_TABLE} (locale, message_key, value, updated_at) \
                 VALUES (?, ?, ?, ?) \
                 ON CONFLICT (locale, message_key) DO UPDATE SET \
                 value = excluded.value, updated_at = excluded.updated_at"
            ),
        };
        let values = vec![
            parsed.as_str().into(),
            key.into(),
            value.into(),
            now_ms().into(),
        ];
        self.db
            .execute_raw(self.statement(&sql, values))
            .await
            .map_err(|error| storage_error("upsert", error))?;

        self.reload().await?;
        self.broadcast_updated(parsed.as_str(), key);
        Ok(())
    }

    /// 删除指定动态覆盖条目；返回数据库是否实际移除了记录。删除后立刻本地重载并广播全节点回退静态 FTL。
    pub async fn remove(&self, locale: &str, key: &str) -> Result<bool, I18nError> {
        let parsed = Locale::parse(locale)?;
        let sql = format!("DELETE FROM {TRANSLATIONS_TABLE} WHERE locale = ? AND message_key = ?");
        let result = self
            .db
            .execute_raw(self.statement(&sql, vec![parsed.as_str().into(), key.into()]))
            .await
            .map_err(|error| storage_error("remove", error))?;
        let removed = result.rows_affected() > 0;
        if removed {
            self.reload().await?;
            self.broadcast_updated(parsed.as_str(), key);
        }
        Ok(removed)
    }

    /// 从数据库全量重载覆盖层，原子替换本地 `ArcSwap<OverlayCatalog>` 并热更新 [`I18n`]。
    pub async fn reload(&self) -> Result<(), I18nError> {
        let rows = self.list(None).await?;
        let mut valid_entries = Vec::with_capacity(rows.len());
        for row in rows {
            let Ok(locale) = Locale::parse(&row.locale) else {
                tracing::warn!(
                    target: "kxed::i18n",
                    locale = %row.locale,
                    key = %row.message_key,
                    "skipping dynamic translation row with invalid locale"
                );
                continue;
            };
            if let Err(error) = validate_message_ftl(&locale, &row.message_key, &row.value) {
                tracing::warn!(
                    target: "kxed::i18n",
                    locale = %locale,
                    key = %row.message_key,
                    error = %error,
                    "skipping dynamic translation row with invalid FTL syntax"
                );
                continue;
            }
            valid_entries.push((locale, row.message_key, row.value));
        }
        let next = Arc::new(OverlayCatalog::from_locale_entries(
            self.i18n.shared_catalog(),
            valid_entries,
        )?);
        self.overlay.store(Arc::clone(&next));
        self.i18n.set_overlay(next);
        Ok(())
    }

    /// 查询数据库中的动态覆盖条目；传入 `Some(locale)` 时按规范化语言筛选，传入 `None` 返回全部记录。
    pub async fn list(&self, locale: Option<&str>) -> Result<Vec<TranslationEntry>, I18nError> {
        let statement = match locale {
            Some(tag) => {
                let parsed = Locale::parse(tag)?;
                let sql = format!(
                    "SELECT locale, message_key, value, updated_at FROM {TRANSLATIONS_TABLE} \
                     WHERE locale = ? ORDER BY message_key"
                );
                self.statement(&sql, vec![parsed.as_str().into()])
            }
            None => {
                let sql = format!(
                    "SELECT locale, message_key, value, updated_at FROM {TRANSLATIONS_TABLE} \
                     ORDER BY locale, message_key"
                );
                Statement::from_string(self.backend(), sql)
            }
        };
        let rows = self
            .db
            .query_all_raw(statement)
            .await
            .map_err(|error| storage_error("list", error))?;
        rows.iter()
            .map(|row| {
                Ok(TranslationEntry {
                    locale: row
                        .try_get_by_index::<String>(0)
                        .map_err(|error| storage_error("decode locale", error))?,
                    message_key: row
                        .try_get_by_index::<String>(1)
                        .map_err(|error| storage_error("decode message_key", error))?,
                    value: row
                        .try_get_by_index::<String>(2)
                        .map_err(|error| storage_error("decode value", error))?,
                    updated_at: row
                        .try_get_by_index::<i64>(3)
                        .map_err(|error| storage_error("decode updated_at", error))?,
                })
            })
            .collect()
    }

    fn broadcast_updated(&self, locale: &str, key: &str) {
        let Some(events) = &self.events else {
            return;
        };
        if let Err(reason) = events.emit(TranslationUpdated {
            locale: locale.to_owned(),
            message_key: key.to_owned(),
        }) {
            tracing::warn!(
                target: "kxed::i18n",
                locale,
                key,
                reason = ?reason,
                "translation update broadcast was not delivered; fallback polling will reconcile"
            );
        }
    }

    fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    /// 语句统一用 `?` 书写，PostgreSQL 在这里转换为 `$n`；本模块语句字面量不含问号。
    fn statement(&self, sql: &str, values: Vec<Value>) -> Statement {
        let backend = self.backend();
        if backend != DbBackend::Postgres {
            return Statement::from_sql_and_values(backend, sql, values);
        }
        let mut text = String::with_capacity(sql.len() + 8);
        let mut position = 0usize;
        for character in sql.chars() {
            if character == '?' {
                position += 1;
                text.push('$');
                text.push_str(&position.to_string());
            } else {
                text.push(character);
            }
        }
        Statement::from_sql_and_values(backend, text, values)
    }
}

fn storage_error(operation: &str, error: DbErr) -> I18nError {
    I18nError::Storage {
        operation: operation.to_owned(),
        message: error.to_string(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
