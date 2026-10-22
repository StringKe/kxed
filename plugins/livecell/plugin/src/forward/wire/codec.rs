//! wire JSON 与 engine 类型之间的换算：Effect 按 kind 标签重建，资产按描述符
//! 在接收节点重建出与发送侧逐字节相同的 source key。

use super::ForwardWireError;
use crate::metrics::LivecellMetrics;

/// Effect 的 wire 形状是 kind 标签的扁平 map（engine 侧自定义 Serialize）。
/// 接收侧按标签重建 Effect：保留字标签对应既有变体，其余按 Custom 处理。
pub(crate) fn effect_to_value(
    effect: &kxed_livecell::Effect,
) -> Result<serde_json::Value, ForwardWireError> {
    serde_json::to_value(effect).map_err(|_| ForwardWireError::Payload)
}

pub(crate) fn effect_from_value(
    value: serde_json::Value,
) -> Result<kxed_livecell::Effect, ForwardWireError> {
    use kxed_livecell::Effect;
    let object = match value {
        serde_json::Value::Object(object) => object,
        _ => return Err(ForwardWireError::Payload),
    };
    let kind = object
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or(ForwardWireError::Payload)?
        .to_string();
    let field = |name: &str| object.get(name).cloned().ok_or(ForwardWireError::Payload);
    Ok(match kind.as_str() {
        "morph" => Effect::Morph {
            target: serde_json::from_value(field("target")?)
                .map_err(|_| ForwardWireError::Payload)?,
            html: serde_json::from_value(field("html")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "redirect" => Effect::Redirect {
            url: serde_json::from_value(field("url")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "navigate" => Effect::Navigate {
            url: serde_json::from_value(field("url")?).map_err(|_| ForwardWireError::Payload)?,
        },
        "validation" => Effect::Validation {
            errors: field("errors")?,
        },
        "event" => Effect::Event {
            name: serde_json::from_value(field("name")?).map_err(|_| ForwardWireError::Payload)?,
            payload: field("payload")?,
        },
        "remount" => Effect::Remount {
            reason: serde_json::from_value(field("reason")?)
                .map_err(|_| ForwardWireError::Payload)?,
        },
        "append" => Effect::Append {
            target: text(&field("target")?)?,
            html: text(&field("html")?)?,
        },
        "stream_insert" => Effect::StreamInsert {
            name: text(&field("name")?)?,
            key: text(&field("key")?)?,
            html: text(&field("html")?)?,
            at: stream_at(&object)?,
        },
        "stream_delete" => Effect::StreamDelete {
            name: text(&field("name")?)?,
            key: text(&field("key")?)?,
        },
        _ => Effect::Custom {
            kind,
            payload: field("payload")?,
        },
    })
}

fn text(value: &serde_json::Value) -> Result<String, ForwardWireError> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or(ForwardWireError::Payload)
}

/// `at` 只认两种落点；`limit` 缺省表示不裁剪，出现时必须是 u32 范围内的正整数。
fn stream_at(
    object: &serde_json::Map<String, serde_json::Value>,
) -> Result<kxed_livecell::StreamAt, ForwardWireError> {
    let at = match object.get("at").and_then(serde_json::Value::as_str) {
        Some("start") => kxed_livecell::StreamAt::start(),
        Some("end") => kxed_livecell::StreamAt::end(),
        _ => return Err(ForwardWireError::Payload),
    };
    match object.get("limit") {
        None => Ok(at),
        Some(limit) => limit
            .as_u64()
            .and_then(|limit| u32::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .map(|limit| at.limit(limit))
            .ok_or(ForwardWireError::Payload),
    }
}

/// 资产描述符与本机注册表对不上：整帧拒绝，不投递一份 key 与内容不一致的资产。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ForeignAsset;

/// 按描述符在接收节点重建 engine 的 Assets。源只取本机注册表与编译期资产表里的 `'static` 值，
/// 对端送来的字符串只用于比对：key 必须与本机源的 key 逐字节相同，否则浏览器按 key 去重会失效；
/// remote URL 必须是本机认得的，未登记的整帧拒绝。File 的哈希本机没有时只丢弃这一项并计数。
pub(crate) fn assets_from_descriptors(
    runtime: &kxed_livecell::LivecellRuntime,
    descriptors: &[kxed_livecell::AssetDescriptor],
    metrics: &LivecellMetrics,
) -> Result<kxed_livecell::Assets, ForeignAsset> {
    use kxed_livecell::{AssetDescriptor, Script, Style};
    let mut assets = kxed_livecell::Assets::default();
    for descriptor in descriptors {
        match descriptor {
            AssetDescriptor::Style { key, source } => {
                match rebuild_source(runtime, "style", key, source)? {
                    Some(source) => assets = assets.styles([Style { source }]),
                    None => report_dropped(key, source, metrics),
                }
            }
            AssetDescriptor::Script {
                key,
                source,
                defer,
                module,
                order,
            } => match rebuild_source(runtime, "script", key, source)? {
                Some(source) => {
                    assets = assets.scripts([Script {
                        source,
                        defer: *defer,
                        module: *module,
                        order: *order,
                    }])
                }
                None => report_dropped(key, source, metrics),
            },
        }
    }
    Ok(assets)
}

/// 丢弃是静默的功能降级：morph 照常投递，页面却少了它依赖的样式或脚本。
/// 日志给出资产 key 与逻辑路径用于定位，计数器让这类降级在 /metrics 上可告警。
fn report_dropped(
    key: &str,
    source: &kxed_livecell::AssetDescriptorSource,
    metrics: &LivecellMetrics,
) {
    metrics.record_relay_asset_drop();
    let logical = match source {
        kxed_livecell::AssetDescriptorSource::File { url } => url.as_str(),
        _ => "",
    };
    tracing::warn!(
        target: "kxed::livecell",
        asset = %key,
        logical_path = %logical,
        "relayed livecell asset is missing from the local registry and was dropped"
    );
}

/// `Ok(None)` 是本机没有这份 File 内容；描述符 key 是 `<kind>:<源 key>`，源 key 必须等于本机源的 key。
fn rebuild_source(
    runtime: &kxed_livecell::LivecellRuntime,
    kind: &str,
    key: &str,
    source: &kxed_livecell::AssetDescriptorSource,
) -> Result<Option<kxed_livecell::AssetSource>, ForeignAsset> {
    use kxed_livecell::{AssetDescriptorSource, AssetSource};
    let source_key = key
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix(':'))
        .ok_or(ForeignAsset)?;
    let local = match source {
        AssetDescriptorSource::File { url } => {
            let request_path = url.strip_prefix("assets/").ok_or(ForeignAsset)?;
            let Some(local) = runtime.registered_file(request_path) else {
                // key 仍须是 file 形状，否则一条未知哈希就能夹带任意 key 进日志与计数。
                return match source_key.starts_with("file:") {
                    true => Ok(None),
                    false => Err(ForeignAsset),
                };
            };
            local
        }
        AssetDescriptorSource::Remote { url } => {
            AssetSource::Remote(runtime.registered_remote(url).ok_or(ForeignAsset)?)
        }
    };
    if local.key() != source_key {
        return Err(ForeignAsset);
    }
    Ok(Some(local))
}
