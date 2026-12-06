use serde::{Deserialize, Serialize};

/// 单组织模式使用的默认租户标识。
pub const DEFAULT_TENANT: &str = "default";

/// 默认组织在 `Tenancy::Single` 启动自动初始化时的显示名称。
pub const DEFAULT_TENANT_NAME: &str = "Default";

/// 框架租户模式：默认 `Single`（单组织无租户感），多租户场景显式开启 `Multi`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tenancy {
    #[default]
    Single,
    Multi,
}

impl Tenancy {
    pub const fn is_single(self) -> bool {
        matches!(self, Self::Single)
    }

    pub const fn is_multi(self) -> bool {
        matches!(self, Self::Multi)
    }
}
