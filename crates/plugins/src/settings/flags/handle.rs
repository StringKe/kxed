use crate::settings::flags::store::{FeatureFlagStore, OverrideRow};
use crate::settings::flags::{FeatureMeta, FeatureRollout, FeaturesError};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};
use tokio::sync::Mutex;

/// 开关名的字节上限，也是覆盖表 `feature` 列的宽度。
pub const MAX_FEATURE_NAME_BYTES: usize = 64;
/// scope 的字节上限（匹配 64 字节 guard + `:` + 256 字节 subject），也是覆盖表 `scope` 列的宽度。
pub const MAX_SCOPE_BYTES: usize = 321;

/// 一条按范围生效的强制覆写。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureScopeOverride {
    pub scope: String,
    pub active: bool,
}

/// 一个已声明开关的当前状态：业务元数据、缺省放量、全局覆写与各范围覆写（按范围名排序）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureSummary {
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub rollout: FeatureRollout,
    pub global: Option<bool>,
    pub scopes: Vec<FeatureScopeOverride>,
}

#[derive(Clone)]
pub(crate) struct DeclaredFeature {
    pub(crate) rollout: FeatureRollout,
    pub(crate) meta: FeatureMeta,
}

/// 线程安全的全局功能开关内存快照句柄，供同步钩子（如 `.with_strict_origin_check(move || snapshot.is_enabled_sync("..."))`）无阻塞读取。
/// 在代码声明、插件启动、后台写操作（`enable`/`disable`/`reset`）与定时刷新时自动同步更新。
#[derive(Clone, Debug, Default)]
pub struct FeatureSnapshot {
    global: Arc<RwLock<HashMap<String, bool>>>,
}

impl FeatureSnapshot {
    /// 零阻塞读取已声明开关的当前全局生效态（`全局覆盖 -> 声明放量`；未声明开关返回 `false`）。
    pub fn is_enabled_sync(&self, name: &str) -> bool {
        self.global
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .copied()
            .unwrap_or(false)
    }

    pub(crate) fn seed(&self, name: &str, enabled: bool) {
        self.global
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned(), enabled);
    }

    pub(crate) fn replace(&self, next: HashMap<String, bool>) {
        *self.global.write().unwrap_or_else(PoisonError::into_inner) = next;
    }
}

/// `ctx.features()?` 返回的句柄。结论按「这个 scope 的覆盖 -> 全局覆盖 -> 声明的放量」依次取第一个有的；覆盖读自本进程最近一次重读的快照，服务进程每 `settings.refresh_interval` 重读一次。
pub struct Features {
    declared: HashMap<Arc<str>, DeclaredFeature>,
    store: Arc<dyn FeatureFlagStore>,
    snapshot: RwLock<Option<Arc<Overrides>>>,
    global_snapshot: FeatureSnapshot,
    reload: Mutex<()>,
}

impl Features {
    pub(crate) fn new(
        declared: HashMap<Arc<str>, DeclaredFeature>,
        store: Arc<dyn FeatureFlagStore>,
        global_snapshot: FeatureSnapshot,
    ) -> Self {
        let initial = declared
            .iter()
            .map(|(name, entry)| (name.to_string(), entry.rollout.admits(name, None)))
            .collect();
        global_snapshot.replace(initial);
        Self {
            declared,
            store,
            snapshot: RwLock::new(None),
            global_snapshot,
            reload: Mutex::new(()),
        }
    }

    /// 零阻塞读取已声明开关的当前全局生效态（`全局覆盖 -> 声明放量`；未声明开关返回 `false`），供同步钩子直接调用无需 `block_on`。
    pub fn is_enabled_sync(&self, name: &str) -> bool {
        self.global_snapshot.is_enabled_sync(name)
    }

    /// 返回与当前 [`Features`] 共享同一份全局内存快照的轻量克隆句柄。
    pub fn snapshot(&self) -> FeatureSnapshot {
        self.global_snapshot.clone()
    }

    /// 读取已声明开关的元数据（业务名称、用途说明与范围覆写配置）。
    pub fn meta(&self, feature: &str) -> Option<&FeatureMeta> {
        self.declared.get(feature).map(|entry| &entry.meta)
    }

    /// `feature` 对 `scope` 是否打开。`scope` 是应用选定的放量对象，如 `user:42` 或 `tenant:acme`，1 到 `MAX_SCOPE_BYTES` 字节；同一个 scope 在全部进程上得到同一结论。
    pub async fn is_active(&self, feature: &str, scope: &str) -> Result<bool, FeaturesError> {
        check_scope(scope)?;
        self.decide(feature, Some(scope)).await
    }

    /// 写入强制打开的覆盖；`scope` 为 `None` 时对全部 scope 生效。本进程立即读到，其他进程在一个重读间隔内读到。
    pub async fn enable(&self, feature: &str, scope: Option<&str>) -> Result<(), FeaturesError> {
        self.set(feature, scope, true).await
    }

    /// 写入强制关闭的覆盖，优先于声明的放量；`scope` 的含义与 [`Features::enable`] 相同。
    pub async fn disable(&self, feature: &str, scope: Option<&str>) -> Result<(), FeaturesError> {
        self.set(feature, scope, false).await
    }

    /// 删除 `enable` 或 `disable` 写入的这一条覆盖，返回是否实际移除了记录。`scope` 为 `None` 时只删全局覆盖，各 scope 的覆盖仍然生效；没有覆盖的 scope 回到代码里声明的放量。生效时机与 [`Features::enable`] 相同。
    pub async fn reset(&self, feature: &str, scope: Option<&str>) -> Result<bool, FeaturesError> {
        self.validate(feature, scope)?;
        let removed = self
            .store
            .remove(feature, scope.unwrap_or_default())
            .await?;
        self.reload_after_write(feature).await;
        Ok(removed)
    }

    /// 列出全部已声明开关及其当前覆盖状态，按开关名排序；范围覆盖按范围名排序。
    /// 调用时会从存储重读最新覆盖，管理页据此展示跨进程最新状态。
    pub async fn list(&self) -> Result<Vec<FeatureSummary>, FeaturesError> {
        self.refresh().await?;
        let overrides = self.current().unwrap_or_default();
        let mut names: Vec<&str> = self.declared.keys().map(Arc::as_ref).collect();
        names.sort_unstable();
        Ok(names
            .into_iter()
            .map(|name| {
                let declared = &self.declared[name];
                let (global, scopes) = match overrides.by_feature.get(name) {
                    Some(forced) => {
                        let mut scopes: Vec<FeatureScopeOverride> = forced
                            .scopes
                            .iter()
                            .map(|(scope, active)| FeatureScopeOverride {
                                scope: scope.clone(),
                                active: *active,
                            })
                            .collect();
                        scopes.sort_by(|left, right| left.scope.cmp(&right.scope));
                        (forced.global, scopes)
                    }
                    None => (None, Vec::new()),
                };
                FeatureSummary {
                    name: name.to_owned(),
                    label: declared.meta.label.clone(),
                    description: declared.meta.description.clone(),
                    category: declared.meta.category.clone(),
                    rollout: declared.rollout,
                    global,
                    scopes,
                }
            })
            .collect())
    }

    /// `scope` 为 `None` 是匿名请求：只看全局覆盖与 `all`、`none` 两种放量，百分比放量按关闭处理。
    pub(crate) async fn decide(
        &self,
        feature: &str,
        scope: Option<&str>,
    ) -> Result<bool, FeaturesError> {
        let rollout = self.rollout(feature)?;
        let overrides = self.overrides().await?;
        let forced = overrides.resolve(feature, scope);
        Ok(forced.unwrap_or_else(|| rollout.admits(feature, scope)))
    }

    /// 重读整张覆盖表并换上新快照；重读串行进行，后完成的一次读到的不比先完成的旧。
    pub(crate) async fn refresh(&self) -> Result<(), FeaturesError> {
        let _serial = self.reload.lock().await;
        let overrides = Overrides::from_rows(self.store.load().await?);
        let global_states = self
            .declared
            .iter()
            .map(|(name, entry)| {
                let active = overrides
                    .resolve(name, None)
                    .unwrap_or_else(|| entry.rollout.admits(name, None));
                (name.to_string(), active)
            })
            .collect();
        *self
            .snapshot
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(overrides));
        self.global_snapshot.replace(global_states);
        Ok(())
    }

    async fn set(
        &self,
        feature: &str,
        scope: Option<&str>,
        active: bool,
    ) -> Result<(), FeaturesError> {
        self.validate(feature, scope)?;
        self.store
            .write(feature, scope.unwrap_or_default(), active)
            .await?;
        self.reload_after_write(feature).await;
        Ok(())
    }

    fn validate(&self, feature: &str, scope: Option<&str>) -> Result<(), FeaturesError> {
        self.rollout(feature)?;
        if let Some(scope) = scope {
            check_scope(scope)?;
        }
        Ok(())
    }

    /// 重读失败保留旧快照，不能把已提交的写入报成失败。
    async fn reload_after_write(&self, feature: &str) {
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, feature, "feature override changed but not reloaded yet");
        }
    }

    fn rollout(&self, feature: &str) -> Result<FeatureRollout, FeaturesError> {
        self.declared
            .get(feature)
            .map(|entry| entry.rollout)
            .ok_or_else(|| FeaturesError::UnknownFeature(feature.to_owned()))
    }

    /// 命令进程启动时不读表，第一次判定时才读。
    async fn overrides(&self) -> Result<Arc<Overrides>, FeaturesError> {
        if let Some(current) = self.current() {
            return Ok(current);
        }
        self.refresh().await?;
        Ok(self.current().unwrap_or_default())
    }

    fn current(&self) -> Option<Arc<Overrides>> {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[derive(Default)]
struct Overrides {
    by_feature: HashMap<String, Forced>,
}

#[derive(Default)]
struct Forced {
    global: Option<bool>,
    scopes: HashMap<String, bool>,
}

impl Overrides {
    fn from_rows(rows: Vec<OverrideRow>) -> Self {
        let mut overrides = Self::default();
        for row in rows {
            let forced = overrides.by_feature.entry(row.feature).or_default();
            if row.scope.is_empty() {
                forced.global = Some(row.active);
            } else {
                forced.scopes.insert(row.scope, row.active);
            }
        }
        overrides
    }

    fn resolve(&self, feature: &str, scope: Option<&str>) -> Option<bool> {
        let forced = self.by_feature.get(feature)?;
        scope
            .and_then(|scope| forced.scopes.get(scope).copied())
            .or(forced.global)
    }
}

pub(crate) fn check_scope(scope: &str) -> Result<(), FeaturesError> {
    if scope.is_empty() || scope.len() > MAX_SCOPE_BYTES {
        return Err(FeaturesError::InvalidScope(format!(
            "a scope is 1 to {MAX_SCOPE_BYTES} bytes"
        )));
    }
    Ok(())
}

/// 开关名进命令行与覆盖表：只用 `[a-z0-9_.-]`，1 到 `MAX_FEATURE_NAME_BYTES` 字节。
pub(crate) fn check_name(name: &str) -> Result<(), String> {
    let allowed = |byte: &u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.' | b'-')
    };
    if name.is_empty()
        || name.len() > MAX_FEATURE_NAME_BYTES
        || !name.as_bytes().iter().all(allowed)
    {
        return Err(format!(
            "features: `{name}` is not a valid feature name; use 1 to {MAX_FEATURE_NAME_BYTES} bytes of a-z, 0-9, `_`, `.` and `-`"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "handle_tests.rs"]
mod handle_tests;
