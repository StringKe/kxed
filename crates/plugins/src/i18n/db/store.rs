use super::event::TranslationUpdated;
use super::schema::{LOCALE_BYTES, MESSAGE_KEY_BYTES};
use super::tables::I18nTables;
use crate::seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, Value,
};
use arc_swap::ArcSwap;
use kxed_i18n::{validate_message_ftl, I18n, I18nError, Locale, OverlayCatalog};
use kxed_runtime::event::EventService;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 异步翻译存储返回 Future 类型别名。
pub type TranslationStoreFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 数据库中的单条动态翻译覆盖记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationEntry {
    pub locale: String,
    pub message_key: String,
    pub value: String,
    pub updated_at: i64,
}

/// 动态翻译覆盖底层存储抽象，支持注入自定义存储（如内存、Redis 或业务分表）。
pub trait TranslationStore: Send + Sync {
    /// 写入或覆盖一条已通过语言与 FTL 语法校验的动态翻译。
    fn upsert<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
        value: &'a str,
        updated_at: i64,
    ) -> TranslationStoreFuture<'a, Result<(), I18nError>>;

    /// 删除指定动态翻译条目，返回是否实际删除了记录。
    fn remove<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
    ) -> TranslationStoreFuture<'a, Result<bool, I18nError>>;

    /// 查询动态翻译条目；`Some(locale)` 按规范化语言筛选，`None` 返回全部记录。
    fn list<'a>(
        &'a self,
        locale: Option<&'a str>,
    ) -> TranslationStoreFuture<'a, Result<Vec<TranslationEntry>, I18nError>>;
}

/// 基于 SeaORM 的默认动态翻译存储实现，支持自定义 [`I18nTables`] 表名配置。
#[derive(Clone)]
pub struct SqlTranslationStore {
    db: Arc<DatabaseConnection>,
    tables: I18nTables,
}

impl SqlTranslationStore {
    pub fn new(db: Arc<DatabaseConnection>, tables: I18nTables) -> Result<Self, I18nError> {
        tables.validate()?;
        Ok(Self { db, tables })
    }

    pub fn tables(&self) -> &I18nTables {
        &self.tables
    }

    fn backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    fn statement(&self, sql: &str, values: Vec<Value>) -> Statement {
        crate::seaorm::sql::statement(self.backend(), sql, values)
    }
}

impl TranslationStore for SqlTranslationStore {
    fn upsert<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
        value: &'a str,
        updated_at: i64,
    ) -> TranslationStoreFuture<'a, Result<(), I18nError>> {
        Box::pin(async move {
            let table = &self.tables.translations;
            let sql = match self.backend() {
                DbBackend::MySql => format!(
                    "INSERT INTO {table} (locale, message_key, value, updated_at) \
                     VALUES (?, ?, ?, ?) \
                     ON DUPLICATE KEY UPDATE value = VALUES(value), updated_at = VALUES(updated_at)"
                ),
                _ => format!(
                    "INSERT INTO {table} (locale, message_key, value, updated_at) \
                     VALUES (?, ?, ?, ?) \
                     ON CONFLICT (locale, message_key) DO UPDATE SET \
                     value = excluded.value, updated_at = excluded.updated_at"
                ),
            };
            let values = vec![
                locale.into(),
                key.into(),
                value.into(),
                updated_at.into(),
            ];
            self.db
                .execute_raw(self.statement(&sql, values))
                .await
                .map_err(|error| storage_error("upsert", error))?;
            Ok(())
        })
    }

    fn remove<'a>(
        &'a self,
        locale: &'a str,
        key: &'a str,
    ) -> TranslationStoreFuture<'a, Result<bool, I18nError>> {
        Box::pin(async move {
            let table = &self.tables.translations;
            let sql = format!("DELETE FROM {table} WHERE locale = ? AND message_key = ?");
            let result = self
                .db
                .execute_raw(self.statement(&sql, vec![locale.into(), key.into()]))
                .await
                .map_err(|error| storage_error("remove", error))?;
            Ok(result.rows_affected() > 0)
        })
    }

    fn list<'a>(
        &'a self,
        locale: Option<&'a str>,
    ) -> TranslationStoreFuture<'a, Result<Vec<TranslationEntry>, I18nError>> {
        Box::pin(async move {
            let table = &self.tables.translations;
            let statement = match locale {
                Some(tag) => {
                    let sql = format!(
                        "SELECT locale, message_key, value, updated_at FROM {table} \
                         WHERE locale = ? ORDER BY message_key"
                    );
                    self.statement(&sql, vec![tag.into()])
                }
                None => {
                    let sql = format!(
                        "SELECT locale, message_key, value, updated_at FROM {table} \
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
        })
    }
}

/// 数据库动态覆盖翻译的运行期句柄：基于 `ArcSwap<OverlayCatalog>` 提供无锁热读，变更落库后即时更新本地并经 Fabric 全节点广播刷新。
/// 多站点场景下表结构保持 `(locale, message_key)` 兼容，动态覆盖层作用于全局公共词库（站点未覆写的公共 key 自动继承数据库动态覆盖）。
pub struct DynamicTranslations {
    store: Arc<dyn TranslationStore>,
    i18n: Arc<I18n>,
    overlay: ArcSwap<OverlayCatalog>,
    events: Option<Arc<EventService>>,
}

impl DynamicTranslations {
    /// 使用默认表名 `kxed_translations` 构造动态翻译运行期句柄。
    pub fn new(
        db: Arc<DatabaseConnection>,
        i18n: Arc<I18n>,
        events: Option<Arc<EventService>>,
    ) -> Self {
        let store = Arc::new(SqlTranslationStore {
            db,
            tables: I18nTables::default(),
        });
        Self::with_store(store, i18n, events)
    }

    /// 使用自定义 [`I18nTables`] 表名配置构造 SQL 动态翻译运行期句柄。
    pub fn with_tables(
        db: Arc<DatabaseConnection>,
        tables: I18nTables,
        i18n: Arc<I18n>,
        events: Option<Arc<EventService>>,
    ) -> Result<Self, I18nError> {
        let store = Arc::new(SqlTranslationStore::new(db, tables)?);
        Ok(Self::with_store(store, i18n, events))
    }

    /// 使用自定义 [`TranslationStore`] 构造动态翻译运行期句柄。
    pub fn with_store(
        store: Arc<dyn TranslationStore>,
        i18n: Arc<I18n>,
        events: Option<Arc<EventService>>,
    ) -> Self {
        let initial = Arc::new(OverlayCatalog::new(i18n.shared_catalog()));
        Self {
            store,
            i18n,
            overlay: ArcSwap::from(initial),
            events,
        }
    }

    /// 返回底层 [`TranslationStore`] 句柄。
    pub fn store(&self) -> &Arc<dyn TranslationStore> {
        &self.store
    }

    /// 无锁获取当前生效的 [`OverlayCatalog`] 快照。
    pub fn snapshot(&self) -> Arc<OverlayCatalog> {
        self.overlay.load_full()
    }

    /// 写入或覆盖一条动态翻译：落库前强校验 BCP 47 标签与 FTL 语法，拒绝损坏文案写入存储。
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

        self.store
            .upsert(parsed.as_str(), key, value, now_ms())
            .await?;
        self.reload().await?;
        self.broadcast_updated(parsed.as_str(), key);
        Ok(())
    }

    /// 删除指定动态覆盖条目；返回存储是否实际移除了记录。删除后立刻本地重载并广播全节点回退静态 FTL。
    pub async fn remove(&self, locale: &str, key: &str) -> Result<bool, I18nError> {
        let parsed = Locale::parse(locale)?;
        let removed = self.store.remove(parsed.as_str(), key).await?;
        if removed {
            self.reload().await?;
            self.broadcast_updated(parsed.as_str(), key);
        }
        Ok(removed)
    }

    /// 从存储全量重载覆盖层，原子替换本地 `ArcSwap<OverlayCatalog>` 并热更新 [`I18n`]。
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

    /// 查询存储中的动态覆盖条目；传入 `Some(locale)` 时按规范化语言筛选，传入 `None` 返回全部记录。
    pub async fn list(&self, locale: Option<&str>) -> Result<Vec<TranslationEntry>, I18nError> {
        match locale {
            Some(tag) => {
                let parsed = Locale::parse(tag)?;
                self.store.list(Some(parsed.as_str())).await
            }
            None => self.store.list(None).await,
        }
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
}

fn storage_error(operation: &str, error: DbErr) -> I18nError {
    I18nError::Storage {
        operation: operation.to_owned(),
        message: error.to_string(),
    }
}

use kxed_utils::time::now_unix_ms_i64 as now_ms;
