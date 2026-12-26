use crate::{
    AssetCollector, AssetDescriptor, Assets, Effect, HtmlBuffer, JsonPatchFrame, PROTOCOL_VERSION,
    RenderSink, RenderSsr, ServerMessage,
};
use std::collections::HashSet;

pub(super) use super::legacy_assets::{
    before_alpine_script_stems, finalize_event_assets, finalize_remount_assets,
    has_before_alpine_scripts, response_descriptors,
};

use super::navigation::NavigationPayload;
use super::{MountedPage, RuntimeError, RuntimeInner, outbound};

pub(super) fn merged_descriptors(
    assets: &Assets,
    views: &[&kxed_view::Assets],
) -> Vec<AssetDescriptor> {
    let mut descriptors = assets.descriptors();
    if views.iter().any(|view| !view.is_empty()) {
        for view in views {
            descriptors.extend(crate::asset::view_assets_to_descriptors(view));
        }
        normalize_descriptors(&mut descriptors);
    }
    super::trace::record_resource(descriptors.len());
    descriptors
}

pub(super) fn navigation_response(
    old_page: &str,
    event_id: &str,
    url: &str,
    mounted: &MountedPage,
    payload: &NavigationPayload,
    notification: &EffectDelivery,
    supports_region_patch: bool,
) -> ServerMessage {
    let mut effects = vec![
        Effect::Morph {
            target: old_page.to_string(),
            html: mounted.html.clone(),
        },
        notification.effect.clone(),
        Effect::Navigate {
            url: url.to_string(),
        },
    ];
    effects.extend(payload.effects.iter().filter_map(|effect| match effect {
        Effect::Navigate { .. } | Effect::Redirect { .. } | Effect::Remount { .. } => None,
        Effect::Morph { target, .. } | Effect::Patch { target, .. }
            if target == old_page
                || target == &mounted.page
                || target == "livecell-notifications" =>
        {
            None
        }
        effect => Some(effect.clone()),
    }));
    let mut assets = mounted.assets.clone();
    assets.extend(&payload.assets);
    assets.extend(&notification.assets);
    let descriptors = response_descriptors(
        &assets,
        &[
            &mounted.view_assets,
            &payload.view_assets,
            &notification.view_assets,
        ],
        supports_region_patch,
    );
    ServerMessage {
        version: PROTOCOL_VERSION,
        page: mounted.page.clone(),
        connection: Some(mounted.connection.clone()),
        csrf: Some(mounted.csrf.clone()),
        event_id: Some(event_id.to_string()),
        revision: mounted.revision,
        returns: payload.returns.clone(),
        dispatches: payload.dispatches.clone(),
        error: payload.error.clone(),
        assets: descriptors,
        effects,
    }
}

pub(super) fn normalize_descriptors(descriptors: &mut Vec<AssetDescriptor>) {
    if descriptors.len() > 1 {
        descriptors.sort_by_key(|descriptor| match descriptor {
            AssetDescriptor::Style { .. } => None,
            AssetDescriptor::Script { order, .. } => Some(*order),
        });
        let mut seen = HashSet::with_capacity(descriptors.len());
        let keep: Vec<_> = descriptors
            .iter()
            .map(|descriptor| seen.insert(descriptor.key()))
            .collect();
        if seen.len() < descriptors.len() {
            let mut keep = keep.into_iter();
            descriptors.retain(|_| keep.next().expect("one flag per descriptor"));
        }
    }
}

/// 组件或推送端直接改了页面里的一块，整页渲染的基线不知道这次改动。通知区不在页面渲染的范围里，不算。
pub(super) fn bypasses_page_render(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Morph { target, .. } | Effect::Patch { target, .. }
            if target != "livecell-notifications"
    )
}

/// 一次 effect 投递连同它渲染所需的 assets；同时是跨节点 Relay 扇出的载荷单位。
#[derive(Clone, Debug)]
pub struct EffectDelivery {
    pub effect: Effect,
    pub assets: Assets,
    pub view_assets: kxed_view::Assets,
}

impl EffectDelivery {
    /// 本机响应、会话字节预算与跨节点转发必须使用同一份清单。
    pub fn descriptors(&self) -> Vec<AssetDescriptor> {
        merged_descriptors(&self.assets, &[&self.view_assets])
    }

    pub fn new(effect: Effect) -> Self {
        Self {
            effect,
            assets: Assets::default(),
            view_assets: kxed_view::Assets::new(),
        }
    }

    pub fn morph(target: impl Into<String>, view: impl RenderSsr) -> Self {
        let mut buf = HtmlBuffer::new();
        let mut collector = AssetCollector::new();
        let mut sink = RenderSink::new(&mut buf, &mut collector);
        view.render_to(&mut sink);
        Self {
            effect: Effect::Morph {
                target: target.into(),
                html: buf.into_string(),
            },
            assets: Assets::default(),
            view_assets: collector.finish(),
        }
    }

    pub fn patch(target: impl Into<String>, frame: JsonPatchFrame) -> Self {
        Self {
            effect: Effect::Patch {
                target: target.into(),
                frame,
            },
            assets: Assets::default(),
            view_assets: kxed_view::Assets::new(),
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
            | Effect::Patch { .. }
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
        let assets = delivery.descriptors();
        outbound::validate_delivery(&delivery.effect, &assets, &self.config)?;
        Ok(assets)
    }

    /// 与 `check_delivery` 同一校验，返回值是这条推送计入 session 推送字节预算的序列化字节数。
    pub(super) fn delivery_bytes(&self, delivery: &EffectDelivery) -> Result<usize, RuntimeError> {
        outbound::validate_delivery(&delivery.effect, &delivery.descriptors(), &self.config)
    }

    pub(super) fn register_delivery(&self, delivery: &EffectDelivery) {
        self.assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(&delivery.assets);
    }
}
