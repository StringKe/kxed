use crate::{
    AssetCollector, AssetDescriptor, Assets, Effect, HtmlBuffer, JsonPatchFrame, PROTOCOL_VERSION,
    RenderSink, RenderSsr, ServerMessage,
};
use std::collections::{BTreeSet, HashSet};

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

pub(super) fn before_alpine_script_stem(descriptor: &AssetDescriptor) -> Option<String> {
    let AssetDescriptor::Script {
        order: crate::ScriptOrder::BeforeAlpine,
        key,
        ..
    } = descriptor
    else {
        return None;
    };
    Some(match key.rsplit_once(':') {
        Some((prefix, hash)) if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            prefix.to_owned()
        }
        _ => key.clone(),
    })
}

pub(super) fn before_alpine_script_stems(descriptors: &[AssetDescriptor]) -> BTreeSet<String> {
    descriptors
        .iter()
        .filter_map(before_alpine_script_stem)
        .collect()
}

pub(super) fn has_before_alpine_scripts(assets: &Assets, views: &[&kxed_view::Assets]) -> bool {
    merged_descriptors(assets, views)
        .iter()
        .any(|d| before_alpine_script_stem(d).is_some())
}

/// 动态响应的资产清单：未声明新能力的旧浏览器在 Alpine 启动后无法安装新 hash 的 `before_alpine` 脚本，重挂时需过滤掉。
pub(super) fn response_descriptors(
    assets: &Assets,
    views: &[&kxed_view::Assets],
    supports_region_patch: bool,
) -> Vec<AssetDescriptor> {
    let mut descriptors = merged_descriptors(assets, views);
    if !supports_region_patch {
        descriptors.retain(|descriptor| before_alpine_script_stem(descriptor).is_none());
    }
    descriptors
}

/// 重挂响应资产清单：同步登记页面已加载的 `BeforeAlpine` 脚本集合，并对旧客户端过滤它们。
pub(super) fn remount_descriptors(
    assets: &Assets,
    views: &[&kxed_view::Assets],
    supports_region_patch: bool,
    loaded: &mut BTreeSet<String>,
) -> Vec<AssetDescriptor> {
    let mut descriptors = merged_descriptors(assets, views);
    loaded.extend(before_alpine_script_stems(&descriptors));
    if !supports_region_patch {
        descriptors.retain(|descriptor| before_alpine_script_stem(descriptor).is_none());
    }
    descriptors
}

/// 事件响应资产清单：旧客户端仅过滤首屏或重挂时已加载过的 `BeforeAlpine` 脚本，首次出现的新组件脚本不静默丢弃。
pub(super) fn event_descriptors(
    assets: &Assets,
    views: &[&kxed_view::Assets],
    supports_region_patch: bool,
    loaded: &mut BTreeSet<String>,
) -> Vec<AssetDescriptor> {
    let mut descriptors = merged_descriptors(assets, views);
    if !supports_region_patch {
        descriptors.retain(|descriptor| {
            before_alpine_script_stem(descriptor).is_none_or(|stem| !loaded.contains(&stem))
        });
    }
    loaded.extend(before_alpine_script_stems(&descriptors));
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
