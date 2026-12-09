use crate::{Assets, Effect, Html};

use super::{outbound, RuntimeError, RuntimeInner};

/// 一次 effect 投递连同它渲染所需的 assets；同时是跨节点 Relay 扇出的载荷单位。
#[derive(Clone, Debug)]
pub struct EffectDelivery {
    pub effect: Effect,
    pub assets: Assets,
}

impl EffectDelivery {
    pub fn new(effect: Effect) -> Self {
        Self {
            effect,
            assets: Assets::default(),
        }
    }

    pub fn morph(target: impl Into<String>, html: Html) -> Self {
        let assets = html.assets().clone();
        Self {
            effect: Effect::Morph {
                target: target.into(),
                html: html.into_string(),
            },
            assets,
        }
    }
}

impl super::LivecellRuntime {
    /// 对端经 Relay 送来的投递在本机落地前的形状准入：只放行服务端主动推送会产生的 effect，再按本机限额复核大小与 URL。
    /// Validation 只属于命令回执，Remount 是框架控制信号，对端不能代发。
    pub fn check_relayed(
        &self,
        effect: &Effect,
        assets: &[crate::AssetDescriptor],
    ) -> Result<(), RuntimeError> {
        match effect {
            Effect::Morph { .. }
            | Effect::Event { .. }
            | Effect::Custom { .. }
            | Effect::Redirect { .. }
            | Effect::Navigate { .. }
            | Effect::Append { .. }
            | Effect::StreamInsert { .. }
            | Effect::StreamDelete { .. } => {}
            Effect::Validation { .. } | Effect::Remount { .. } => {
                return Err(RuntimeError::InvalidResponse("relayed effect kind"));
            }
        }
        outbound::validate_delivery(effect, assets, &self.inner.config).map(drop)
    }
}

impl RuntimeInner {
    pub(super) fn check_delivery(
        &self,
        delivery: &EffectDelivery,
    ) -> Result<Vec<crate::AssetDescriptor>, RuntimeError> {
        let assets = delivery.assets.descriptors();
        outbound::validate_delivery(&delivery.effect, &assets, &self.config)?;
        Ok(assets)
    }

    /// 与 `check_delivery` 同一校验，返回值是这条推送计入 session 推送字节预算的序列化字节数。
    pub(super) fn delivery_bytes(&self, delivery: &EffectDelivery) -> Result<usize, RuntimeError> {
        let assets = delivery.assets.descriptors();
        outbound::validate_delivery(&delivery.effect, &assets, &self.config)
    }

    pub(super) fn register_delivery(&self, delivery: &EffectDelivery) {
        self.assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(&delivery.assets);
    }
}
