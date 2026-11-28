//! 成员面后端选择配置：`chitchat`（默认加密 gossip）或 `static`（无 UDP 固定节点列表）。

use super::FabricConfigError;
use serde::Deserialize;

/// 成员面实现选择：`Chitchat` 使用加密 UDP gossip 同步存活视图；`Static` 使用固定节点列表且不绑定 UDP 端口。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FabricMembershipBackend {
    #[default]
    Chitchat,
    Static,
}

impl FabricMembershipBackend {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chitchat => "chitchat",
            Self::Static => "static",
        }
    }
}

pub(super) fn parse_membership_backend(
    value: Option<&str>,
) -> Result<FabricMembershipBackend, FabricConfigError> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(FabricMembershipBackend::Chitchat);
    };
    match value.to_ascii_lowercase().as_str() {
        "chitchat" => Ok(FabricMembershipBackend::Chitchat),
        "static" => Ok(FabricMembershipBackend::Static),
        _ => Err(FabricConfigError::Invalid(
            "fabric.membership.backend must be \"chitchat\" or \"static\"".into(),
        )),
    }
}
