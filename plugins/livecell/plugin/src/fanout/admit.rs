//! 入站 Relay 的准入。组 PSK 只证明对端是集群成员，不证明它送来的 effect 安全：来源必须是存活的非本机成员，
//! effect 只限服务端主动推送的几种，按本机限额复核大小与 URL，携带 HTML 的 effect 再过一遍可执行标记的结构检查。
//! 资产重建在准入之后，帧在占用投递顺序锁与序号之前就被拒绝。

use super::markup::check_markup;
use crate::forward::{effect_from_value, LcRelay};
use crate::mesh::{LivecellMesh, OwnerId};
use kxed_livecell::{Effect, LivecellRuntime};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// 来源不在存活成员表里，或声称来自本机。
    Source,
    /// effect 无法解码、类型不允许或超出本机限额。
    Effect,
    /// morph HTML 含脚本类元素、内联事件属性、脚本 URL 或无法无歧义切分的写法。
    Markup(&'static str),
}

pub(super) fn admit_source(mesh: &dyn LivecellMesh, source: OwnerId) -> Result<(), Refusal> {
    if source == mesh.local_owner() || !mesh.live_owners().contains(&source) {
        return Err(Refusal::Source);
    }
    Ok(())
}

/// 取走 relay 的 effect 值解码，避免为大 morph 复制一份 JSON。
pub(super) fn admit_relay(
    mesh: &dyn LivecellMesh,
    runtime: &LivecellRuntime,
    source: OwnerId,
    relay: &mut LcRelay,
) -> Result<Effect, Refusal> {
    admit_source(mesh, source)?;
    let value = std::mem::take(&mut relay.delivery.effect);
    let effect = effect_from_value(value).map_err(|_| Refusal::Effect)?;
    runtime
        .check_relayed(&effect, &relay.delivery.assets)
        .map_err(|_| Refusal::Effect)?;
    if let Effect::Morph { html, .. }
    | Effect::Append { html, .. }
    | Effect::StreamInsert { html, .. } = &effect
    {
        check_markup(html).map_err(Refusal::Markup)?;
    }
    Ok(effect)
}
