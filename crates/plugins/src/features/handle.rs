use crate::features::store::{FeatureStore, OverrideRow};
use crate::features::{FeatureMeta, FeatureRollout, FeaturesError};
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
    pub rollout: FeatureRollout,
    pub global: Option<bool>,
    pub scopes: Vec<FeatureScopeOverride>,
}

#[derive(Clone)]
pub(crate) struct DeclaredFeature {
    pub(crate) rollout: FeatureRollout,
    pub(crate) meta: FeatureMeta,
}

/// `ctx.features()?` 返回的句柄。结论按「这个 scope 的覆盖 -> 全局覆盖 -> 声明的放量」依次取第一个有的；覆盖读自本进程最近一次重读的快照，服务进程每 `features.refresh_interval` 重读一次。
pub struct Features {
    declared: HashMap<Arc<str>, DeclaredFeature>,
    store: FeatureStore,
    snapshot: RwLock<Option<Arc<Overrides>>>,
    reload: Mutex<()>,
}

impl Features {
    pub(crate) fn new(declared: HashMap<Arc<str>, DeclaredFeature>, store: FeatureStore) -> Self {
        Self {
            declared,
            store,
            snapshot: RwLock::new(None),
            reload: Mutex::new(()),
        }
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
        *self
            .snapshot
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(overrides));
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
mod tests {
    use super::{check_name, check_scope, Overrides};
    use crate::features::store::OverrideRow;

    fn row(feature: &str, scope: &str, active: bool) -> OverrideRow {
        OverrideRow {
            feature: feature.to_owned(),
            scope: scope.to_owned(),
            active,
        }
    }

    #[test]
    fn a_scope_override_beats_the_global_one() {
        let overrides =
            Overrides::from_rows(vec![row("beta", "", true), row("beta", "user:7", false)]);
        assert_eq!(overrides.resolve("beta", Some("user:7")), Some(false));
        assert_eq!(overrides.resolve("beta", Some("user:8")), Some(true));
        assert_eq!(overrides.resolve("beta", None), Some(true));
        assert_eq!(overrides.resolve("other", Some("user:7")), None);
    }

    #[test]
    fn names_and_scopes_are_bounded() {
        assert!(check_name("billing-v2").is_ok());
        assert!(check_name(&"a".repeat(64)).is_ok());
        for bad in ["", "Billing", "billing v2", "billing/v2", &"a".repeat(65)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert!(check_scope("user:7").is_ok());
        assert!(check_scope(&format!("{}:{}", "g".repeat(64), "s".repeat(256))).is_ok());
        assert!(check_scope("").is_err());
        assert!(check_scope(&"s".repeat(322)).is_err());
    }
}
