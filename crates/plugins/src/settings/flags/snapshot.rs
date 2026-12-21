//! 特性开关的内存快照结构、名称/作用域校验与覆盖解析。

use crate::settings::flags::store::OverrideRow;
use crate::settings::flags::{FeatureMeta, FeatureRollout, FeaturesError};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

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

#[derive(Default)]
pub(super) struct Overrides {
    pub(super) by_feature: HashMap<String, Forced>,
}

#[derive(Default)]
pub(super) struct Forced {
    pub(super) global: Option<bool>,
    pub(super) scopes: HashMap<String, bool>,
}

impl Overrides {
    pub(super) fn from_rows(rows: Vec<OverrideRow>) -> Self {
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

    pub(super) fn resolve(&self, feature: &str, scope: Option<&str>) -> Option<bool> {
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
