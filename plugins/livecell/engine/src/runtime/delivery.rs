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
            .expect("Livecell asset registry")
            .extend(&delivery.assets);
    }
}
